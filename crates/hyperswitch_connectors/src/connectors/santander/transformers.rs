use api_models::payments::{
    AccountType, BeneficiaryDetails, BoletoPaymentTypeConstraints, CalculationType, DiscountTier,
    DiscountType, FeatureMetadata, PollConfig, ProtestType, QrCodeInformation, SantanderData,
    SantanderJourneyName, SantanderMandatePeriodicity, SantanderPaymentDiscountRules,
    VoucherNextStepData,
};
use common_enums::{enums, AttemptStatus, BoletoDocumentKind, ExpiryType, PixKey};
use common_utils::{
    errors::CustomResult,
    ext_traits::{Encode, ValueExt},
    types::{AmountConvertor, StringMajorUnit, StringMajorUnitForConnector},
};
use crc::{Algorithm, Crc};
use error_stack::ResultExt;
use hyperswitch_domain_models::{
    payment_method_data::{BankTransferData, BoletoVoucherData, PaymentMethodData, VoucherData},
    router_data::{AccessToken, ConnectorAuthType, ErrorResponse, RouterData},
    router_flow_types::{
        mandate_revoke::MandateRevoke,
        merchant_connector_webhook_management::ConnectorWebhookRegister,
        payments::PushNotification, AuthorizeSessionToken, GenerateQr, SetupMandate,
    },
    router_request_types::{
        merchant_connector_webhook_management::ConnectorWebhookRegisterRequest,
        AuthorizeSessionTokenData, CurrentFlowInfo, GenerateQrRequestData,
        MandateRevokeRequestData, PaymentsAuthorizeRetryData, PaymentsSyncData,
        PaymentsUpdatePostConfirmData, PushNotificationRequestData, ResponseId,
        SetupMandateRequestData,
    },
    router_response_types::{
        merchant_connector_webhook_management::ConnectorWebhookRegisterResponse, MandateReference,
        MandateRevokeResponseData, PaymentsResponseData, RefundsResponseData,
    },
    types::{
        ConnectorWebhookRegisterRouterData, MandateRevokeRouterData, PaymentsAuthorizeRouterData,
        PaymentsCancelRouterData, PaymentsPreAuthorizeCancelRouterData,
        PaymentsPushNotificationRouterData, PaymentsSyncRouterData,
        PaymentsUpdatePostConfirmRouterData, RefundsRouterData,
    },
};
use hyperswitch_interfaces::{
    consts::{NO_ERROR_CODE, NO_ERROR_MESSAGE},
    errors,
};
use hyperswitch_masking::{ExposeInterface, PeekInterface, Secret};
use router_env::logger;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use url::Url;

use super::{responses, santander_constants};
use crate::{
    connectors::santander::{
        requests::{
            AccessTokenUrlPath, BoletoAdditionalFields, BoletoMetadataPatch, Discount,
            DiscountObject, Environment, JourneyData, Periodicidade, RecurrenceActivation,
            RecurrenceCalendar, RecurrenceDebtor, RecurrenceLink, RecurrenceValue, RetryPolicy,
            SantanderAccountType, SantanderAuthRequest, SantanderAuthType,
            SantanderBoletoCancelOperation, SantanderBoletoCancelRequest,
            SantanderBoletoPaymentRequest, SantanderBoletoWebhookRegisterRequest,
            SantanderCancelRecurrenceRequest, SantanderCancelRecurrenceStatus, SantanderDebtor,
            SantanderDiscountType, SantanderGrantType, SantanderMetadataObject,
            SantanderMetadataPatch, SantanderPaymentRequest, SantanderPaymentsCancelRequest,
            SantanderPixAutomaticCalendarRequest, SantanderPixAutomaticDestinationRequest,
            SantanderPixAutomaticSolicitationRequest, SantanderPixAutomaticoCobrCalendario,
            SantanderPixAutomaticoCobrCancelRequest, SantanderPixAutomaticoCobrCancelStatus,
            SantanderPixAutomaticoCobrRequest, SantanderPixAutomaticoCobrValor,
            SantanderPixAutomaticoRecebedor, SantanderPixCancelRequest,
            SantanderPixDueDateCalendarRequest, SantanderPixImmediateCalendarRequest,
            SantanderPixQRPaymentRequest, SantanderPixRequestCalendar,
            SantanderPostProcessingStepRequest, SantanderProtestType, SantanderRefundRequest,
            SantanderRouterData, SantanderSetupMandateRequest, SantanderValue, SantanderValueType,
            SantanderWebhookRegisterRequest,
        },
        responses::{
            Beneficiary, Key, Payer, RecurrenceStatus, SanatanderAccessTokenResponse,
            SanatanderTokenResponse, SantanderAdditionalInfo, SantanderBoletoDocumentKind,
            SantanderBoletoPaymentType, SantanderBoletoStatus,
            SantanderBoletoWebhookRegisterResponse, SantanderCobrAttemptStatus,
            SantanderCobrAttemptType, SantanderCreatePixPayloadLocationResponse,
            SantanderDocumentKind, SantanderEmptyResponse, SantanderJourneyType,
            SantanderPaymentStatus, SantanderPaymentsResponse, SantanderPaymentsSyncResponse,
            SantanderPixAutomaticRecResponse, SantanderPixAutomaticSolicitationResponse,
            SantanderPixAutomaticoCobrStatus, SantanderPixAutomaticoCobrSyncResponse,
            SantanderPixAutomaticoCobrWebhookEntry, SantanderPixAutomaticoRecWebhookBody,
            SantanderPixAutomaticoRecWebhookEntry, SantanderPixKeyType,
            SantanderPixQRCodePaymentsResponse, SantanderPixQRCodeSyncResponse,
            SantanderPixWebhookRegisterResponse, SantanderPreAuthorizeVoidResponse,
            SantanderRefundResponse, SantanderRefundStatus, SantanderSetupMandateResponse,
            SantanderUpdateResponse, SantanderVoidStatus, WaitScreenData,
        },
    },
    types::{RefreshTokenRouterData, RefundsResponseRouterData, ResponseRouterData},
    utils::{
        self as connector_utils, PaymentsAuthorizeRequestData, QrImage, RouterData as RouterDataExt,
    },
};

type Error = error_stack::Report<errors::ConnectorError>;

fn get_pix_automatico_cit_mandate_metadata(
    feature_metadata: Option<&FeatureMetadata>,
) -> Result<Option<Secret<Value>>, Error> {
    let mandate_details = feature_metadata
        .and_then(|metadata| metadata.pix_automatico_additional_details.as_ref())
        .and_then(|pix_automatico_details| match pix_automatico_details {
            api_models::payments::PixAutomaticoAdditionalDetails::PixAutomaticoPush(push) => {
                push.mandate_details.as_ref()
            }
            api_models::payments::PixAutomaticoAdditionalDetails::PixAutomaticoQr(qr) => {
                qr.mandate_details.as_ref()
            }
            api_models::payments::PixAutomaticoAdditionalDetails::PixAutomaticoMit(_) => None,
        });

    mandate_details
        .map(|details| details.encode_to_value().map(Secret::new))
        .transpose()
        .change_context(errors::ConnectorError::ParsingFailed)
        .attach_printable("Failed to serialize Pix Automático mandate details")
}

impl<T> From<(StringMajorUnit, T)> for SantanderRouterData<T> {
    fn from((amount, item): (StringMajorUnit, T)) -> Self {
        Self {
            amount,
            router_data: item,
        }
    }
}

impl
    TryFrom<
        ResponseRouterData<
            AuthorizeSessionToken,
            SantanderCreatePixPayloadLocationResponse,
            AuthorizeSessionTokenData,
            PaymentsResponseData,
        >,
    > for RouterData<AuthorizeSessionToken, AuthorizeSessionTokenData, PaymentsResponseData>
{
    type Error = error_stack::Report<errors::ConnectorError>;

    fn try_from(
        item: ResponseRouterData<
            AuthorizeSessionToken,
            SantanderCreatePixPayloadLocationResponse,
            AuthorizeSessionTokenData,
            PaymentsResponseData,
        >,
    ) -> Result<Self, Self::Error> {
        Ok(Self {
            session_token: Some(item.response.id.to_string()),
            response: Ok(PaymentsResponseData::SessionTokenResponse {
                session_token: item.response.id.to_string(),
            }),
            ..item.data
        })
    }
}

impl
    TryFrom<
        ResponseRouterData<
            PushNotification,
            SantanderPixAutomaticSolicitationResponse,
            PushNotificationRequestData,
            PaymentsResponseData,
        >,
    > for RouterData<PushNotification, PushNotificationRequestData, PaymentsResponseData>
{
    type Error = Error;

    fn try_from(
        item: ResponseRouterData<
            PushNotification,
            SantanderPixAutomaticSolicitationResponse,
            PushNotificationRequestData,
            PaymentsResponseData,
        >,
    ) -> Result<Self, Self::Error> {
        let expires_in_secs = item
            .data
            .request
            .feature_metadata
            .as_ref()
            .ok_or(errors::ConnectorError::MissingRequiredField {
                field_name: "feature_metadata".into(),
            })?
            .get_pix_automatico_push_expiry_time()
            .change_context(errors::ConnectorError::ParsingFailed)
            .attach_printable("Failed to get pix_automatico_push expiry time")?;

        let metadata = get_wait_screen_metadata(u64::from(expires_in_secs))?;

        let status = item
            .response
            .status
            .map(AttemptStatus::from)
            .unwrap_or(AttemptStatus::Pending);
        let resource_id = ResponseId::ConnectorTransactionId(item.response.id_rec.clone().expose());
        let connector_response_reference_id = Some(item.response.id_solic_rec.clone().expose());
        let mandate_reference = Some(MandateReference {
            connector_mandate_id: Some(item.response.id_rec.clone().expose()),
            payment_method_id: None,
            mandate_metadata: get_pix_automatico_cit_mandate_metadata(
                item.data.request.feature_metadata.as_ref(),
            )?,
            connector_mandate_request_reference_id: Some(
                item.response.id_solic_rec.clone().expose(),
            ),
        });

        Ok(Self {
            status,
            response: Ok(PaymentsResponseData::TransactionResponse {
                resource_id,
                redirection_data: Box::new(None),
                mandate_reference: Box::new(mandate_reference),
                connector_metadata: metadata,
                network_txn_id: None,
                network_txn_link_id: None,
                connector_response_reference_id,
                incremental_authorization_allowed: None,
                authentication_data: None,
                charges: None,
                payment_account_reference: None,
            }),
            ..item.data
        })
    }
}

impl
    TryFrom<
        ResponseRouterData<
            GenerateQr,
            SantanderPixAutomaticRecResponse,
            GenerateQrRequestData,
            PaymentsResponseData,
        >,
    > for RouterData<GenerateQr, GenerateQrRequestData, PaymentsResponseData>
{
    type Error = Error;

    fn try_from(
        item: ResponseRouterData<
            GenerateQr,
            SantanderPixAutomaticRecResponse,
            GenerateQrRequestData,
            PaymentsResponseData,
        >,
    ) -> Result<Self, Self::Error> {
        let status = AttemptStatus::from(item.response.status);
        let journey = item
            .response
            .dados_qr
            .as_ref()
            .map(|qr_data| qr_data.jornada.clone())
            .ok_or(errors::ConnectorError::MissingRequiredField {
                field_name: "response.dadosQR.jornada".into(),
            })?;
        let expiry_type = journey.clone().and_then(Option::<ExpiryType>::from);
        let connector_metadata = match item
            .response
            .dados_qr
            .as_ref()
            .and_then(|dados_qr| dados_qr.pix_copia_e_cola.clone())
        {
            Some(pix_copia_e_cola) => convert_pix_data_to_value(pix_copia_e_cola, expiry_type)?,
            None => None,
        };
        let connector_mandate_request_reference_id = item
            .response
            .ativacao
            .as_ref()
            .and_then(|activation| activation.dados_jornada.as_ref())
            .and_then(|journey| journey.txid.clone());
        let mandate_reference = Box::new(Some(MandateReference {
            connector_mandate_id: Some(item.response.id_rec.clone().expose()),
            payment_method_id: None,
            mandate_metadata: get_pix_automatico_cit_mandate_metadata(
                item.data.request.feature_metadata.as_ref(),
            )?,
            connector_mandate_request_reference_id: connector_mandate_request_reference_id.clone(),
        }));
        let connector_transaction_id = match journey.as_ref() {
            Some(SantanderJourneyType::Jornada3 | SantanderJourneyType::Jornada4) => Some(
                connector_mandate_request_reference_id
                    .unwrap_or_else(|| item.data.connector_request_reference_id.clone()),
            ),
            Some(SantanderJourneyType::Jornada2) | None => {
                Some(item.response.id_rec.clone().expose())
            }
            Some(SantanderJourneyType::Jornada1 | SantanderJourneyType::AguardandoDefinicao) => {
                None
            }
        };
        let resource_id = connector_transaction_id
            .map(ResponseId::ConnectorTransactionId)
            .unwrap_or(ResponseId::NoResponseId);

        Ok(Self {
            status,
            response: Ok(PaymentsResponseData::TransactionResponse {
                resource_id,
                redirection_data: Box::new(None),
                mandate_reference,
                connector_metadata,
                network_txn_id: None,
                network_txn_link_id: None,
                connector_response_reference_id: None,
                incremental_authorization_allowed: None,
                authentication_data: None,
                charges: None,
                payment_account_reference: None,
            }),
            ..item.data
        })
    }
}

impl TryFrom<&Option<common_utils::pii::SecretSerdeValue>> for SantanderMetadataObject {
    type Error = error_stack::Report<errors::ConnectorError>;
    fn try_from(
        meta_data: &Option<common_utils::pii::SecretSerdeValue>,
    ) -> Result<Self, Self::Error> {
        let metadata = connector_utils::to_connector_meta_from_secret::<Self>(meta_data.clone())
            .change_context(errors::ConnectorError::InvalidConnectorConfig {
                config: "metadata",
            })?;
        Ok(metadata)
    }
}

pub fn format_emv_field(id: &str, value: &str) -> String {
    format!("{id}{:02}{value}", value.len())
}

fn format_field(id: &str, value: &str) -> String {
    format!("{}{:02}{}", id, value.len(), value)
}

pub fn generate_emv_string(
    cidade: &str,
    amount: &str,
    country: enums::CountryAlpha2,
    merchant_name: &str,
    transaction_id: String,
    location: String,
) -> Result<String, errors::ConnectorError> {
    // ID 00: Payload Format Indicator
    let payload_format_indicator = format_field("00", "01");

    // ID 01: Point of Initiation Method
    let point_of_initiation_method = format_field("01", "12");

    // ID 26: Merchant Account Information
    let gui = format_field("00", "br.gov.bcb.pix");
    let loc = format_field("25", &location);
    let merchant_account_information = format_field("26", &format!("{}{}", gui, loc));

    // ID 52: Merchant Category Code
    let merchant_category_code = format_field("52", "0000");

    // ID 53: Transaction Currency
    let transaction_currency = format_field("53", "986");

    // ID 54: Transaction Amount
    let transaction_amount = format_field("54", amount);

    // ID 58: Country Code
    let country_code = format_field("58", &country.to_string());

    // ID 59: Merchant Name
    let merchant_name = format_field("59", merchant_name);

    // ID 60: Merchant City
    let merchant_city = format_field("60", cidade); // to consume from req

    // Format subfield 05 with the actual TXID
    // This is an optional field to be sent while creating the copy-and-paste data for Pix QR Code
    // If sent, pass the first 25 or last 25 letters, if not passed then pass 3 astericks
    let reference_label = format_field("05", &transaction_id.chars().take(25).collect::<String>());

    // Wrap it inside ID 62
    let additional_data = format_field("62", &reference_label);

    let emv_without_crc = format!(
        "{payload_format_indicator}{point_of_initiation_method}{merchant_account_information}{merchant_category_code}{transaction_currency}{transaction_amount}{country_code}{merchant_name}{merchant_city}{additional_data}",
    );
    // CRC16-CCITT-FALSE constant
    const CRC16_CCITT_FALSE: Algorithm<u16> = Algorithm {
        width: 16,
        poly: 0x1021,
        init: 0xFFFF,
        refin: false,
        refout: false,
        xorout: 0x0000,
        check: 0x29B1,
        residue: 0x0000,
    };

    // ID 63: CRC16
    let crc_payload = format!("{}6304", emv_without_crc);
    let crc_value = Crc::<u16>::new(&CRC16_CCITT_FALSE).checksum(crc_payload.as_bytes());
    let crc_hex = format!("{:04X}", crc_value);

    Ok(format!("{}{}", crc_payload, crc_hex))
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SantanderPSyncBoletoRequest {
    payer_document_number: Secret<i64>,
}

impl TryFrom<&ConnectorAuthType> for SantanderAuthType {
    type Error = error_stack::Report<errors::ConnectorError>;
    fn try_from(auth_type: &ConnectorAuthType) -> Result<Self, Self::Error> {
        match auth_type {
            ConnectorAuthType::CertificateAuth {
                certificate,
                private_key,
            } => Ok(Self {
                client_id: certificate.to_owned(),
                client_secret: private_key.to_owned(),
            }),
            _ => Err(errors::ConnectorError::FailedToObtainAuthType.into()),
        }
    }
}

impl TryFrom<(&RefreshTokenRouterData, &SantanderMetadataObject)> for SantanderAuthRequest {
    type Error = error_stack::Report<errors::ConnectorError>;
    fn try_from(
        item: (&RefreshTokenRouterData, &SantanderMetadataObject),
    ) -> Result<Self, Self::Error> {
        let (client_id, client_secret) = match item.0.payment_method_type {
            Some(enums::PaymentMethodType::PixQr) => {
                let pix_mca_metadata = item
                    .1
                    .pix_qr
                    .as_ref()
                    .ok_or(errors::ConnectorError::NoConnectorMetaData)?;
                Ok((
                    pix_mca_metadata.client_id.clone(),
                    pix_mca_metadata.client_secret.clone(),
                ))
            }
            Some(enums::PaymentMethodType::PixAutomaticoPush) => {
                let pix_mca_metadata = item
                    .1
                    .pix_automatico_push
                    .as_ref()
                    .ok_or(errors::ConnectorError::NoConnectorMetaData)?;
                Ok((
                    pix_mca_metadata.client_id.clone(),
                    pix_mca_metadata.client_secret.clone(),
                ))
            }
            Some(enums::PaymentMethodType::PixAutomaticoQr) => {
                let pix_mca_metadata = item
                    .1
                    .pix_automatico_qr
                    .as_ref()
                    .ok_or(errors::ConnectorError::NoConnectorMetaData)?;
                Ok((
                    pix_mca_metadata.client_id.clone(),
                    pix_mca_metadata.client_secret.clone(),
                ))
            }
            Some(enums::PaymentMethodType::Boleto) => {
                let boleto_mca_metadata = item
                    .1
                    .boleto
                    .as_ref()
                    .ok_or(errors::ConnectorError::NoConnectorMetaData)?;
                Ok((
                    boleto_mca_metadata.client_id.clone(),
                    boleto_mca_metadata.client_secret.clone(),
                ))
            }
            _ => Err(error_stack::report!(errors::ConnectorError::NotSupported {
                message: item.0.payment_method.to_string(),
                connector: "Santander".into(),
            })),
        }?;

        Ok(Self {
            client_id,
            client_secret,
            grant_type: SantanderGrantType::ClientCredentials,
        })
    }
}

impl TryFrom<&ConnectorAuthType> for SantanderAuthRequest {
    type Error = error_stack::Report<errors::ConnectorError>;

    fn try_from(connector_auth_type: &ConnectorAuthType) -> Result<Self, Self::Error> {
        let auth_details = SantanderAuthType::try_from(connector_auth_type)?;

        Ok(Self {
            client_id: auth_details.client_id,
            client_secret: auth_details.client_secret,
            grant_type: SantanderGrantType::ClientCredentials,
        })
    }
}

impl<F, T> TryFrom<ResponseRouterData<F, SanatanderAccessTokenResponse, T, AccessToken>>
    for RouterData<F, T, AccessToken>
{
    type Error = error_stack::Report<errors::ConnectorError>;

    fn try_from(
        item: ResponseRouterData<F, SanatanderAccessTokenResponse, T, AccessToken>,
    ) -> Result<Self, Self::Error> {
        match item.response {
            SanatanderAccessTokenResponse::Response(res) => match res {
                SanatanderTokenResponse::Pix(pix_response) => Ok(Self {
                    response: Ok(AccessToken {
                        token: pix_response.access_token,
                        expires: pix_response
                            .expires_in
                            .parse::<i64>()
                            .change_context(errors::ConnectorError::ParsingFailed)?,
                    }),
                    ..item.data
                }),
                SanatanderTokenResponse::PixAutomaticoBoleto(boleto_response) => Ok(Self {
                    response: Ok(AccessToken {
                        token: boleto_response.access_token,
                        expires: boleto_response.expires_in,
                    }),
                    ..item.data
                }),
            },
            SanatanderAccessTokenResponse::Error(error) => Ok(Self {
                response: Err(ErrorResponse {
                    code: error.error_type,
                    message: error.title,
                    reason: Some(error.detail),
                    status_code: error.status,
                    attempt_status: None,
                    connector_transaction_id: None,
                    network_decline_code: None,
                    network_advice_code: None,
                    network_error_message: None,
                    connector_metadata: None,
                    connector_response_reference_id: None,
                }),
                ..item.data
            }),
        }
    }
}

impl TryFrom<&SantanderRouterData<&PaymentsAuthorizeRouterData>> for SantanderPaymentRequest {
    type Error = Error;
    fn try_from(
        value: &SantanderRouterData<&PaymentsAuthorizeRouterData>,
    ) -> Result<Self, Self::Error> {
        // Check if this is a MIT (Merchant Initiated Transaction) for PixAutomaticoPush or PixAutomaticoQr
        if value.router_data.request.is_mit_payment()
            && matches!(
                value.router_data.request.payment_method_type,
                Some(enums::PaymentMethodType::PixAutomaticoPush)
                    | Some(enums::PaymentMethodType::PixAutomaticoQr)
            )
        {
            // Handle MIT recurring charge creation via cobr endpoint
            return Ok(Self::PixAutomaticoCobr(Box::new(
                SantanderPixAutomaticoCobrRequest::try_from(value)?,
            )));
        }
        match value.router_data.request.payment_method_data.clone() {
            PaymentMethodData::BankTransfer(ref bank_transfer_data) => {
                Self::try_from((value, bank_transfer_data.as_ref()))
            }
            PaymentMethodData::Voucher(ref voucher_data) => match voucher_data {
                VoucherData::Boleto(boleto_data) => Self::try_from((value, boleto_data.as_ref())),
                _ => Err(errors::ConnectorError::NotImplemented(
                    crate::utils::get_unimplemented_payment_method_error_message("Santander"),
                )
                .into()),
            },
            _ => Err(errors::ConnectorError::NotImplemented(
                crate::utils::get_unimplemented_payment_method_error_message("Santander"),
            ))?,
        }
    }
}

impl TryFrom<&SantanderRouterData<&PaymentsSyncRouterData>> for SantanderPSyncBoletoRequest {
    type Error = Error;
    fn try_from(value: &SantanderRouterData<&PaymentsSyncRouterData>) -> Result<Self, Self::Error> {
        let payer_document_number: i64 = value
            .router_data
            .connector_request_reference_id
            .parse()
            .map_err(|_| errors::ConnectorError::ParsingFailed)?;

        Ok(Self {
            payer_document_number: Secret::new(payer_document_number),
        })
    }
}

impl
    TryFrom<(
        &SantanderRouterData<&PaymentsAuthorizeRouterData>,
        &BoletoVoucherData,
    )> for SantanderPaymentRequest
{
    type Error = Error;
    fn try_from(
        value: (
            &SantanderRouterData<&PaymentsAuthorizeRouterData>,
            &BoletoVoucherData,
        ),
    ) -> Result<Self, Self::Error> {
        let santander_mca_metadata =
            SantanderMetadataObject::try_from(&value.0.router_data.connector_meta_data)?;

        let boleto_mca_metadata = santander_mca_metadata
            .boleto
            .ok_or(errors::ConnectorError::NoConnectorMetaData)?;

        let nsu_code = Some(value.0.router_data.connector_request_reference_id.clone());

        let bank_number = nsu_code.clone();

        let due_date = Some(
            value
                .0
                .router_data
                .request
                .feature_metadata
                .as_ref()
                .and_then(|fm| fm.boleto_additional_details.as_ref())
                .and_then(|details| details.due_date)
                .ok_or(errors::ConnectorError::MissingRequiredField {
                    field_name: "feature_metadata.boleto_additional_details.due_date".into(),
                })?,
        );

        let covenant_code = value
            .0
            .router_data
            .request
            .feature_metadata
            .clone()
            .and_then(|data| {
                data.get_optional_boleto_covenant_code()
                    .or(Some(boleto_mca_metadata.covenant_code.clone()))
            });

        let key = Some(Key {
            key_type: value
                .0
                .router_data
                .request
                .feature_metadata
                .as_ref()
                .and_then(|data| {
                    data.get_boleto_pix_key_and_value()
                        .0
                        .map(SantanderPixKeyType::from)
                })
                .or(boleto_mca_metadata.pix_key_type),
            dict_key: value
                .0
                .router_data
                .request
                .feature_metadata
                .as_ref()
                .and_then(|data| data.get_boleto_pix_key_and_value().1)
                .or(boleto_mca_metadata.pix_key_value.clone()),
        });

        let messages = value
            .0
            .router_data
            .request
            .billing_descriptor
            .clone()
            .and_then(|data| {
                data.statement_descriptor.map(|s| {
                    vec![
                        s,
                        value.0.router_data.description.clone().unwrap_or_default(),
                    ]
                })
            });

        let customer_document_details = value
            .0
            .router_data
            .customer_document_details
            .clone()
            .ok_or(errors::ConnectorError::MissingRequiredField {
                field_name: "customer.document_details".into(),
            })?;

        let (document_type, document_number) = match customer_document_details.document_type {
            common_types::customers::DocumentKind::Cpf => (
                SantanderDocumentKind::Cpf,
                Some(customer_document_details.document_number),
            ),
            common_types::customers::DocumentKind::Cnpj => (
                SantanderDocumentKind::Cnpj,
                Some(customer_document_details.document_number),
            ),
            common_types::customers::DocumentKind::Psn
            | common_types::customers::DocumentKind::Other => (
                SantanderDocumentKind::Cpf,
                Some(customer_document_details.document_number),
            ),
        };

        let order_id = value
            .0
            .router_data
            .request
            .merchant_order_reference_id
            .clone();

        let payer = Some(Payer {
            name: value.0.router_data.get_billing_full_name()?,
            document_type: Some(document_type),
            document_number,
            address: Some(Secret::new(
                [
                    value.0.router_data.get_billing_line1()?,
                    value.0.router_data.get_billing_line2()?,
                ]
                .map(|s| s.expose())
                .join(" "),
            )),
            neighborhood: Some(value.0.router_data.get_billing_line1()?),
            city: Some(Secret::new(value.0.router_data.get_billing_city()?)),
            state: Some(value.0.router_data.get_billing_state()?),
            zip_code: Some(value.0.router_data.get_billing_zip()?),
        });

        let (
            (beneficiary, discount, document_kind),
            (fine_percentage, fine_quantity_days, interest_percentage, iof_percentage),
            (protest_type, protest_quantity_days, write_off_quantity_days),
            (
                payment_type,
                value_type,
                parcels_quantity,
                min_value_or_percentage,
                max_value_or_percentage,
            ),
        ) = get_boleto_additional_fields_from_connector_metadata(
            value.0.router_data.request.feature_metadata.clone(),
        );

        Ok(Self::Boleto(Box::new(SantanderBoletoPaymentRequest {
            environment: Some(Environment::Producao),
            nsu_code,
            nsu_date: Some(
                common_utils::date_time::now()
                    .date()
                    .format(&time::macros::format_description!("[year]-[month]-[day]"))
                    .change_context(errors::ConnectorError::DateFormattingFailed)?,
            ),
            covenant_code,
            bank_number,
            client_number: order_id.clone(),
            due_date: Some(format_as_date_only(due_date)?),
            issue_date: Some(
                common_utils::date_time::now()
                    .date()
                    .format(&time::macros::format_description!("[year]-[month]-[day]"))
                    .change_context(errors::ConnectorError::DateFormattingFailed)?,
            ),
            nominal_value: Some(value.0.amount.to_owned()),
            participant_code: order_id,
            payer,
            beneficiary,
            document_kind,
            discount,
            fine_percentage,
            fine_quantity_days,
            interest_percentage,
            protest_type,
            protest_quantity_days,
            write_off_quantity_days,
            payment_type,
            parcels_quantity,
            value_type,
            min_value_or_percentage,
            max_value_or_percentage,
            iof_percentage,
            deduction_value: None,
            sharing: None,
            tx_id: None,
            key,
            messages,
        })))
    }
}

impl
    TryFrom<(
        &SantanderRouterData<&PaymentsAuthorizeRouterData>,
        &BankTransferData,
    )> for SantanderPaymentRequest
{
    type Error = Error;
    fn try_from(
        value: (
            &SantanderRouterData<&PaymentsAuthorizeRouterData>,
            &BankTransferData,
        ),
    ) -> Result<Self, Self::Error> {
        // Regular Pix QR payment flow
        let santander_mca_metadata =
            SantanderMetadataObject::try_from(&value.0.router_data.connector_meta_data)?;

        let mca_chave = match value.0.router_data.payment_method_type {
            Some(enums::PaymentMethodType::PixQr) => Some(
                santander_mca_metadata
                    .pix_qr
                    .ok_or(errors::ConnectorError::NoConnectorMetaData)
                    .attach_printable("Failed to get pix qr mca metadata")?
                    .pix_key_value,
            ),
            Some(enums::PaymentMethodType::PixAutomaticoQr) => Some(
                santander_mca_metadata
                    .pix_automatico_qr
                    .ok_or(errors::ConnectorError::NoConnectorMetaData)
                    .attach_printable("Failed to get pix automatico qr mca metadata")?
                    .pix_key_value,
            ),
            _ => None,
        };

        let customer_document_details = value
            .0
            .router_data
            .customer_document_details
            .clone()
            .ok_or(errors::ConnectorError::MissingRequiredField {
                field_name: "customer.document_details".into(),
            })?;
        let (cpf, cnpj) = match customer_document_details.document_type {
            common_types::customers::DocumentKind::Cpf => {
                (Some(customer_document_details.document_number), None)
            }
            common_types::customers::DocumentKind::Cnpj => {
                (None, Some(customer_document_details.document_number))
            }
            common_types::customers::DocumentKind::Psn
            | common_types::customers::DocumentKind::Other => {
                (Some(customer_document_details.document_number), None)
            }
        };

        let (calendar, debtor) = match &value
            .0
            .router_data
            .request
            .feature_metadata
            .as_ref()
            .and_then(|f| f.pix_additional_details.as_ref())
        {
            Some(api_models::payments::PixAdditionalDetails::Immediate(val)) => {
                let cal =
                    SantanderPixRequestCalendar::Immediate(SantanderPixImmediateCalendarRequest {
                        expiracao: val.time,
                    });
                let debt = Some(SantanderDebtor {
                    cnpj,
                    nome: Some(value.0.router_data.get_billing_full_name()?),
                    logradouro: None,
                    cidade: None,
                    uf: None,
                    cep: None,
                    cpf,
                });

                (Some(cal), debt)
            }
            Some(api_models::payments::PixAdditionalDetails::Scheduled(val)) => {
                let cal =
                    SantanderPixRequestCalendar::Scheduled(SantanderPixDueDateCalendarRequest {
                        data_de_vencimento: format_as_date_only(Some(val.date))?,
                        validade_apos_vencimento: val.validity_after_expiration,
                    });

                let debt = Some(SantanderDebtor {
                    cpf,
                    nome: Some(value.0.router_data.get_billing_full_name()?),
                    logradouro: None,
                    cidade: None,
                    uf: None,
                    cep: None,
                    cnpj,
                });

                (Some(cal), debt)
            }
            None => {
                let cal =
                    SantanderPixRequestCalendar::Immediate(SantanderPixImmediateCalendarRequest {
                        expiracao: 3600, // default 1 hour
                    });

                let debt = Some(SantanderDebtor {
                    cnpj,
                    nome: Some(value.0.router_data.get_billing_full_name()?),
                    logradouro: None,
                    cidade: None,
                    uf: None,
                    cep: None,
                    cpf,
                });

                (Some(cal), debt)
            }
        };

        let info_adicionais = value
            .0
            .router_data
            .request
            .metadata
            .as_ref()
            .and_then(|m| m.as_object())
            .map(|m| {
                m.iter()
                    .map(|(k, v)| SantanderAdditionalInfo {
                        nome: k.clone().into(),
                        valor: v.as_str().unwrap_or_default().to_string(),
                    })
                    .collect::<Vec<_>>()
            });

        if let Some(ref info_list) = info_adicionais {
            for info in info_list {
                let nome_str: &str = &info.nome.clone().expose();
                let valor_str: &str = &info.valor;
                if nome_str.len() > 50 {
                    return Err(errors::ConnectorError::MaxFieldLengthViolated {
                        connector: "Santander".to_string(),
                        field_name: "metadata.key".to_string(),
                        max_length: 50,
                        received_length: nome_str.len(),
                    }
                    .into());
                }
                if valor_str.len() > 150 {
                    return Err(errors::ConnectorError::MaxFieldLengthViolated {
                        connector: "Santander".to_string(),
                        field_name: "metadata.value".to_string(),
                        max_length: 150,
                        received_length: valor_str.len(),
                    }
                    .into());
                }
            }
        }

        let chave = value
            .0
            .router_data
            .request
            .feature_metadata
            .clone()
            .and_then(|data| data.get_pix_key_and_value().1)
            .or(mca_chave);

        let solicitacao_pagador = value
            .0
            .router_data
            .request
            .billing_descriptor
            .clone()
            .and_then(|data| data.statement_descriptor);

        if let Some(ref solicitacao) = solicitacao_pagador {
            if solicitacao.len() > 140 {
                return Err(errors::ConnectorError::MaxFieldLengthViolated {
                    connector: "Santander".to_string(),
                    field_name: "statement_descriptor".to_string(),
                    max_length: 140,
                    received_length: solicitacao.len(),
                }
                .into());
            }
        }

        Ok(Self::PixQR(Box::new(SantanderPixQRPaymentRequest {
            calendario: calendar,
            devedor: debtor,
            valor: Some(SantanderValue {
                original: value.0.amount.to_owned(),
            }),
            chave,
            solicitacao_pagador,
            info_adicionais,
        })))
    }
}

impl TryFrom<&SantanderRouterData<&PaymentsAuthorizeRouterData>>
    for SantanderPixAutomaticoCobrRequest
{
    type Error = Error;
    fn try_from(
        value: &SantanderRouterData<&PaymentsAuthorizeRouterData>,
    ) -> Result<Self, Self::Error> {
        let mit_data = value
            .router_data
            .request
            .feature_metadata
            .clone()
            .and_then(|metadata| metadata.pix_automatico_additional_details)
            .and_then(|pix_automatico| match pix_automatico {
                api_models::payments::PixAutomaticoAdditionalDetails::PixAutomaticoMit(mit) => {
                    Some(mit)
                }
                _ => None,
            })
            .ok_or(errors::ConnectorError::MissingRequiredField {
                field_name: "feature_metadata.pix_automatico_additional_details.mit".into(),
            })?;

        let santander_mca_metadata =
            SantanderMetadataObject::try_from(&value.router_data.connector_meta_data)?;

        // Priority: feature_metadata.receiver_details > connector_meta_data
        // Use connector_meta_data based on payment_method_type
        let (branch_code, account_number, account_type) = match mit_data.receiver_details {
            Some(receiver_details) => {
                let branch = receiver_details.branch_code.clone();
                let account = receiver_details.account_number.clone();
                let acc_type = receiver_details.account_type;

                match value.router_data.request.payment_method_type {
                    Some(enums::PaymentMethodType::PixAutomaticoPush) => {
                        let push_metadata = santander_mca_metadata
                            .pix_automatico_push
                            .ok_or(errors::ConnectorError::NoConnectorMetaData)?;

                        // branch_code is optional
                        let final_branch = branch.or(push_metadata.branch_code);

                        let final_account = account.or(push_metadata.account_number).ok_or(
                            errors::ConnectorError::MissingRequiredField {
                                field_name: "account_number".into(),
                            },
                        )?;

                        let final_account_type = acc_type
                            .map(SantanderAccountType::from)
                            .or_else(|| push_metadata.account_type.map(SantanderAccountType::from))
                            .ok_or(errors::ConnectorError::MissingRequiredField {
                                field_name: "account_type".into(),
                            })?;

                        (final_branch, final_account, final_account_type)
                    }
                    Some(enums::PaymentMethodType::PixAutomaticoQr) => {
                        let qr_metadata = santander_mca_metadata
                            .pix_automatico_qr
                            .ok_or(errors::ConnectorError::NoConnectorMetaData)?;

                        // branch_code is optional
                        let final_branch = branch.or(qr_metadata.branch_code);

                        let final_account = account.or(qr_metadata.account_number).ok_or(
                            errors::ConnectorError::MissingRequiredField {
                                field_name: "account_number".into(),
                            },
                        )?;

                        let final_account_type = acc_type
                            .map(SantanderAccountType::from)
                            .or_else(|| qr_metadata.account_type.map(SantanderAccountType::from))
                            .ok_or(errors::ConnectorError::MissingRequiredField {
                                field_name: "account_type".into(),
                            })?;

                        (final_branch, final_account, final_account_type)
                    }
                    _ => {
                        return Err(errors::ConnectorError::NotSupported {
                            message: format!(
                                "Payment method type {:?} is not supported for mandates",
                                value.router_data.request.payment_method_type
                            ),
                            connector: "Santander".into(),
                        }
                        .into());
                    }
                }
            }
            None => {
                // If receiver_details doesn't exist, use connector_meta_data entirely
                match value.router_data.request.payment_method_type {
                    Some(enums::PaymentMethodType::PixAutomaticoPush) => {
                        let push_metadata = santander_mca_metadata
                            .pix_automatico_push
                            .ok_or(errors::ConnectorError::NoConnectorMetaData)?;

                        // branch_code is optional
                        (
                            push_metadata.branch_code,
                            push_metadata.account_number.ok_or(
                                errors::ConnectorError::MissingRequiredField {
                                    field_name: "account_number".into(),
                                },
                            )?,
                            push_metadata
                                .account_type
                                .map(SantanderAccountType::from)
                                .ok_or(errors::ConnectorError::MissingRequiredField {
                                    field_name: "account_type".into(),
                                })?,
                        )
                    }
                    Some(enums::PaymentMethodType::PixAutomaticoQr) => {
                        let qr_metadata = santander_mca_metadata
                            .pix_automatico_qr
                            .ok_or(errors::ConnectorError::NoConnectorMetaData)?;

                        // branch_code is optional
                        (
                            qr_metadata.branch_code,
                            qr_metadata.account_number.ok_or(
                                errors::ConnectorError::MissingRequiredField {
                                    field_name: "account_number".into(),
                                },
                            )?,
                            qr_metadata
                                .account_type
                                .map(SantanderAccountType::from)
                                .ok_or(errors::ConnectorError::MissingRequiredField {
                                    field_name: "account_type".into(),
                                })?,
                        )
                    }
                    _ => {
                        return Err(errors::ConnectorError::NotSupported {
                            message: format!(
                                "Payment method type {:?} is not supported for mandates",
                                value.router_data.request.payment_method_type
                            ),
                            connector: "Santander".into(),
                        }
                        .into());
                    }
                }
            }
        };

        let recebedor = SantanderPixAutomaticoRecebedor {
            agencia: branch_code,
            conta: account_number,
            tipo_conta: account_type,
        };

        let id_rec = value.router_data.request.get_connector_mandate_id()?;

        // Use mandate_execution_date from MIT data if provided, otherwise default to current date + 1 day
        let due_date = match mit_data.mandate_execution_date {
            Some(exec_date) => format_as_date_only(Some(exec_date))?,
            None => common_utils::date_time::now()
                .assume_utc()
                .checked_add(time::Duration::days(1))
                .ok_or(errors::ConnectorError::DateFormattingFailed)?
                .date()
                .format(&time::macros::format_description!("[year]-[month]-[day]"))
                .change_context(errors::ConnectorError::DateFormattingFailed)?,
        };

        let original_due_date = SantanderRetryData::parse_date(&due_date)
            .ok_or(errors::ConnectorError::DateFormattingFailed)?;
        SantanderRetryData::validate_dates(&mit_data.retry_dates, Some(original_due_date))
            .ok_or(errors::ConnectorError::InvalidDataFormat {
                field_name: "feature_metadata.pix_automatico_additional_details.retry_dates: expected at most three distinct dates within seven days after the original due date".into(),
            })?;

        let calendario = SantanderPixAutomaticoCobrCalendario {
            data_de_vencimento: due_date,
        };

        let ajuste_dia_util = mit_data.auto_adjust_date.unwrap_or(true);

        let valor = SantanderPixAutomaticoCobrValor {
            original: value.amount.to_owned(),
        };

        let (info_adicional, info_source) =
            if let Some(desc) = value.router_data.description.clone() {
                (Some(desc), "description")
            } else if let Some(stmt_desc) = value
                .router_data
                .request
                .billing_descriptor
                .as_ref()
                .and_then(|bd| bd.statement_descriptor.clone())
            {
                (Some(stmt_desc), "statement_descriptor")
            } else {
                (None, "")
            };

        if let Some(ref info) = info_adicional {
            if info.len() > 140 {
                return Err(errors::ConnectorError::MaxFieldLengthViolated {
                    connector: "Santander".to_string(),
                    field_name: info_source.to_string(),
                    max_length: 140,
                    received_length: info.len(),
                }
                .into());
            }
        }

        let devedor = Some(SantanderDebtor {
            cpf: None,
            cnpj: None,
            nome: Some(value.router_data.get_billing_full_name()?),
            logradouro: None,
            cidade: None,
            uf: None,
            cep: None,
        });

        Ok(Self {
            id_rec: id_rec.into(),
            info_adicional,
            calendario,
            valor,
            ajuste_dia_util,
            recebedor,
            devedor,
        })
    }
}

impl From<SantanderPaymentStatus> for AttemptStatus {
    fn from(item: SantanderPaymentStatus) -> Self {
        match item {
            SantanderPaymentStatus::Ativa => Self::AuthenticationPending,
            SantanderPaymentStatus::Concluida => Self::Charged,
            SantanderPaymentStatus::RemovidaPeloUsuarioRecebedor => Self::Voided,
            SantanderPaymentStatus::RemovidaPeloPsp => Self::Failure,
        }
    }
}

// Helper function to convert SantanderPixAutomaticoCobrStatus to AttemptStatus with MIT flag
fn cobr_status_to_attempt_status(
    status: SantanderPixAutomaticoCobrStatus,
    is_mit: bool,
) -> AttemptStatus {
    match status {
        SantanderPixAutomaticoCobrStatus::Criada => match is_mit {
            false => AttemptStatus::AuthenticationPending,
            true => AttemptStatus::Pending,
        },
        SantanderPixAutomaticoCobrStatus::Ativa => AttemptStatus::AuthenticationPending,
        SantanderPixAutomaticoCobrStatus::Concluida => AttemptStatus::Charged,
        SantanderPixAutomaticoCobrStatus::Expirada => AttemptStatus::Failure,
        SantanderPixAutomaticoCobrStatus::Rejeitada => AttemptStatus::Failure,
        SantanderPixAutomaticoCobrStatus::Cancelada => AttemptStatus::Voided,
        SantanderPixAutomaticoCobrStatus::Unknown => AttemptStatus::Pending,
    }
}

/// Helper function to determine AttemptStatus from cobr sync response.
/// For CONCLUIDA status, only marks as Charged if endToEndId is present in the pix array.
fn cobr_sync_status_to_attempt_status(
    cobr_data: &SantanderPixAutomaticoCobrSyncResponse,
) -> AttemptStatus {
    match cobr_data.status {
        SantanderPixAutomaticoCobrStatus::Criada => AttemptStatus::Pending,
        SantanderPixAutomaticoCobrStatus::Ativa => AttemptStatus::Pending,
        SantanderPixAutomaticoCobrStatus::Concluida => {
            // Only mark as Charged if endToEndId is present in the pix object
            let has_end_to_end_id = cobr_data
                .pix
                .as_ref()
                .and_then(|pix_list| pix_list.first())
                .map(|pix| !pix.end_to_end_id.clone().expose().is_empty())
                .unwrap_or(false);
            if has_end_to_end_id {
                AttemptStatus::Charged
            } else {
                AttemptStatus::Failure
            }
        }
        SantanderPixAutomaticoCobrStatus::Expirada => AttemptStatus::Failure,
        SantanderPixAutomaticoCobrStatus::Rejeitada => AttemptStatus::Failure,
        SantanderPixAutomaticoCobrStatus::Cancelada => AttemptStatus::Voided,
        SantanderPixAutomaticoCobrStatus::Unknown => AttemptStatus::Pending,
    }
}

fn cobr_webhook_status_to_attempt_status(
    entry: &SantanderPixAutomaticoCobrWebhookEntry,
) -> AttemptStatus {
    match entry.status {
        SantanderPixAutomaticoCobrStatus::Criada
        | SantanderPixAutomaticoCobrStatus::Ativa
        | SantanderPixAutomaticoCobrStatus::Unknown => AttemptStatus::Pending,
        SantanderPixAutomaticoCobrStatus::Concluida => {
            let has_end_to_end_id = entry
                .pix
                .as_ref()
                .and_then(|pix_list| pix_list.first())
                .is_some_and(|pix| !pix.end_to_end_id.clone().expose().is_empty());
            if has_end_to_end_id {
                AttemptStatus::Charged
            } else {
                AttemptStatus::Failure
            }
        }
        SantanderPixAutomaticoCobrStatus::Expirada
        | SantanderPixAutomaticoCobrStatus::Rejeitada
        | SantanderPixAutomaticoCobrStatus::Cancelada => AttemptStatus::Failure,
    }
}

/// Shared view of a collection attempt from PSync or webhook history.
pub(super) struct CobrAttempt<'a> {
    kind: SantanderCobrAttemptType,
    date: Option<&'a str>,
    status: SantanderCobrAttemptStatus,
    rejection: Option<&'a responses::SantanderCobrAttemptRejection>,
}

impl<'a> CobrAttempt<'a> {
    /// Normalizes PSync and webhook attempt entries into the same representation.
    fn history_from_response(response: &'a SantanderPaymentsSyncResponse) -> Vec<Self> {
        match response {
            SantanderPaymentsSyncResponse::PixAutomaticoCobrSync(charge) => charge
                .tentativas
                .iter()
                .flatten()
                .map(|attempt| Self {
                    kind: attempt.tipo,
                    date: attempt.data_liquidacao.as_deref(),
                    status: attempt.status,
                    rejection: attempt.rejeicao.as_ref(),
                })
                .collect(),
            SantanderPaymentsSyncResponse::PixAutomaticoCobrWebhook(notification) => notification
                .cobsr
                .first()
                .into_iter()
                .flat_map(|charge| charge.tentativas.iter().flatten())
                .map(|attempt| Self {
                    kind: attempt.tipo,
                    date: attempt.data_liquidacao.as_deref(),
                    status: attempt.status,
                    rejection: attempt.rejeicao.as_ref(),
                })
                .collect(),
            _ => Vec::new(),
        }
    }

    /// Finds exactly one original scheduled attempt or native retry matching the saved date.
    /// Missing or ambiguous matches return `None`.
    fn find_matching_attempt<'b>(
        attempts: &'b [Self],
        metadata: Option<&serde_json::Value>,
    ) -> Option<&'b Self> {
        let retry_date = metadata
            .and_then(|metadata| metadata.get("pix_native_retry_date"))
            .and_then(serde_json::Value::as_str);
        let mut matches = attempts.iter().filter(|attempt| match retry_date {
            Some(date) => {
                attempt.kind == SantanderCobrAttemptType::NativeRetry
                    && SantanderRetryData::parse_date(date).is_some_and(|date| {
                        attempt.date.and_then(SantanderRetryData::parse_date) == Some(date)
                    })
            }
            None => attempt.kind == SantanderCobrAttemptType::Scheduled,
        });
        let first = matches.next()?;
        match matches.next() {
            None => Some(first),
            Some(_) => None,
        }
    }

    /// Preserves saved retry-date fields when building a new connector response.
    pub(super) fn extract_retry_metadata(request: &PaymentsSyncData) -> Option<serde_json::Value> {
        let metadata = request
            .connector_meta
            .as_ref()?
            .as_object()?
            .iter()
            .filter(|(key, _)| {
                matches!(
                    key.as_str(),
                    "pix_native_retry_date"
                        | "pix_native_retry_requested_date"
                        | "pix_native_retry_due_date"
                )
            })
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect::<serde_json::Map<_, _>>();
        metadata
            .contains_key("pix_native_retry_date")
            .then_some(metadata.into())
    }

    /// Resolves status using history for the current attempt rather than an older shared-TXID failure.
    /// `None` delegates to normal connector handling; an unmatched active retry remains pending.
    pub fn reconcile_current_attempt(
        request: &PaymentsSyncData,
        response: &'a SantanderPaymentsSyncResponse,
        status_code: u16,
    ) -> Option<Result<enums::AttemptStatus, ErrorResponse>> {
        let retry_date = request
            .connector_meta
            .as_ref()
            .and_then(|metadata| metadata.get("pix_native_retry_date"))
            .and_then(serde_json::Value::as_str);
        let is_retry = retry_date.is_some();
        let should_reconcile =
            is_retry || SantanderRetryData::has_retry_dates(request.feature_metadata.as_ref());

        let collection = match response {
            SantanderPaymentsSyncResponse::PixAutomaticoCobrSync(charge) => {
                Some((&charge.txid, charge.status))
            }
            SantanderPaymentsSyncResponse::PixAutomaticoCobrWebhook(notification) => notification
                .cobsr
                .first()
                .map(|charge| (&charge.txid, charge.status)),
            _ => None,
        };

        match collection {
            Some((_, SantanderPixAutomaticoCobrStatus::Unknown)) => {
                Some(Ok(enums::AttemptStatus::Pending))
            }
            Some((txid, status))
                if should_reconcile
                    && !matches!(
                        status,
                        SantanderPixAutomaticoCobrStatus::Concluida
                            | SantanderPixAutomaticoCobrStatus::Cancelada
                    ) =>
            {
                let is_failed_collection = matches!(
                    status,
                    SantanderPixAutomaticoCobrStatus::Rejeitada
                        | SantanderPixAutomaticoCobrStatus::Expirada
                );
                let attempts = Self::history_from_response(response);
                let expected_attempt =
                    Self::find_matching_attempt(&attempts, request.connector_meta.as_ref());
                let outcome = match expected_attempt {
                    Some(attempt)
                        if matches!(
                            attempt.status,
                            SantanderCobrAttemptStatus::Rejeitada
                                | SantanderCobrAttemptStatus::Expirada
                                | SantanderCobrAttemptStatus::Cancelada
                        ) =>
                    {
                        Some(Err((attempt.status.as_ref(), attempt.rejection)))
                    }
                    None if is_retry => {
                        logger::warn!(
                            connector_transaction_id = %txid,
                            retry_date = ?retry_date,
                            history_entry_count = attempts.len(),
                            "Missing or ambiguous retry history; keeping the attempt pending"
                        );
                        Some(Ok(enums::AttemptStatus::Pending))
                    }
                    // Shared TXIDs can have several old failures. Wait for evidence about this retry.
                    _ if is_retry => Some(Ok(enums::AttemptStatus::Pending)),
                    None if is_failed_collection => Some(Err((status.as_ref(), None))),
                    _ => None,
                };

                outcome.map(|outcome| {
                    outcome.map_err(|(failure_status, rejection)| ErrorResponse {
                        code: rejection
                            .map_or(failure_status, |reason| &reason.codigo)
                            .to_owned(),
                        message: rejection
                            .map_or(failure_status, |reason| &reason.descricao)
                            .to_owned(),
                        reason: rejection.map(|reason| reason.descricao.clone()),
                        status_code,
                        attempt_status: Some(enums::AttemptStatus::Failure),
                        connector_transaction_id: Some(txid.clone()),
                        ..ErrorResponse::default()
                    })
                })
            }
            _ => None,
        }
    }
}

/// Validated transaction reference and settlement date for a native retry request.
pub(super) struct SantanderRetryData {
    pub connector_transaction_id: String,
    pub settlement_date: time::Date,
}

impl TryFrom<&PaymentsAuthorizeRetryData> for SantanderRetryData {
    type Error = error_stack::Report<errors::ConnectorError>;

    fn try_from(request: &PaymentsAuthorizeRetryData) -> Result<Self, Self::Error> {
        let transaction_id = &request.connector_transaction_id;
        if !(santander_constants::PIX_MIN_LEN_PAYMENT_ID
            ..=santander_constants::PIX_MAX_LEN_PAYMENT_ID)
            .contains(&transaction_id.len())
            || !transaction_id
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric())
        {
            return Err(errors::ConnectorError::InvalidDataFormat {
                field_name: "connector_transaction_id".into(),
            }
            .into());
        }
        let settlement_date = Self::settlement_date_for_attempt(
            request.feature_metadata.as_ref(),
            request.attempt_count,
        )
        .ok_or(errors::ConnectorError::InvalidDataFormat {
            field_name: "feature_metadata.pix_automatico_additional_details.retry_dates".into(),
        })?;
        Ok(Self {
            connector_transaction_id: transaction_id.clone(),
            settlement_date,
        })
    }
}

impl SantanderRetryData {
    /// Parses a YYYY-MM-DD calendar date.
    pub(super) fn parse_date(date: &str) -> Option<time::Date> {
        time::Date::parse(
            date,
            time::macros::format_description!("[year]-[month]-[day]"),
        )
        .ok()
    }

    /// Sorts retry dates and checks the three-date limit, uniqueness, and seven-day window.
    /// The window check applies when the original due date is available.
    fn validate_dates(
        dates: &[String],
        original_due_date: Option<time::Date>,
    ) -> Option<Vec<time::Date>> {
        let mut parsed = dates
            .iter()
            .map(|date| Self::parse_date(date))
            .collect::<Option<Vec<_>>>()?;
        parsed.sort_unstable();
        let are_distinct = parsed.windows(2).all(|dates| dates[0] != dates[1]);
        let is_within_window = original_due_date.is_none_or(|due_date| {
            parsed.iter().all(|date| {
                let days_after_due_date = (*date - due_date).whole_days();
                (1..=7).contains(&days_after_due_date)
            })
        });
        (parsed.len() <= 3 && are_distinct && is_within_window).then_some(parsed)
    }

    /// Selects a date in chronological order: payment attempts 2 through 4 use retry dates 1 through 3.
    fn settlement_date_for_attempt(
        metadata: Option<&api_models::payments::FeatureMetadata>,
        attempt_count: i16,
    ) -> Option<time::Date> {
        match metadata?.pix_automatico_additional_details.as_ref()? {
            api_models::payments::PixAutomaticoAdditionalDetails::PixAutomaticoMit(mit)
                if (2..=4).contains(&attempt_count) =>
            {
                let dates = Self::validate_dates(
                    &mit.retry_dates,
                    mit.mandate_execution_date.map(|date| date.date()),
                )?;
                let retry_index = usize::try_from(attempt_count - 2).ok()?;
                dates.get(retry_index).copied()
            }
            _ => None,
        }
    }

    /// Checks that the date is after today's calendar date at UTC-03:00.
    fn is_future_date(date: time::Date) -> bool {
        let today = common_utils::date_time::now()
            .assume_utc()
            .to_offset(time::macros::offset!(-3))
            .date();
        date > today
    }

    /// Checks whether the payment metadata contains a native retry schedule.
    fn has_retry_dates(metadata: Option<&FeatureMetadata>) -> bool {
        matches!(
            metadata.and_then(|metadata| metadata.pix_automatico_additional_details.as_ref()),
            Some(api_models::payments::PixAutomaticoAdditionalDetails::PixAutomaticoMit(mit))
                if !mit.retry_dates.is_empty()
        )
    }

    /// Checks that the next attempt has a valid scheduled date that is still in the future.
    pub(super) fn is_eligible(metadata: Option<&FeatureMetadata>, attempt_count: i16) -> bool {
        Self::settlement_date_for_attempt(metadata, attempt_count).is_some_and(Self::is_future_date)
    }

    /// Rechecks the settlement date immediately before submitting the retry request.
    pub(super) fn validate_submission_date(&self) -> CustomResult<(), errors::ConnectorError> {
        match Self::is_future_date(self.settlement_date) {
            true => Ok(()),
            false => Err(errors::ConnectorError::InvalidDataFormat {
                field_name: "feature_metadata.pix_automatico_additional_details.retry_dates: expected a future date".into(),
            }.into()),
        }
    }
}

impl From<SantanderBoletoStatus> for AttemptStatus {
    fn from(item: SantanderBoletoStatus) -> Self {
        match item {
            SantanderBoletoStatus::Ativo => Self::AuthenticationPending,
            SantanderBoletoStatus::Baixado => Self::Voided,
            SantanderBoletoStatus::Liquidado => Self::Charged,
            SantanderBoletoStatus::LiquidadoParcialmente => Self::PartialChargedAndChargeable,
        }
    }
}

impl From<RecurrenceStatus> for AttemptStatus {
    fn from(item: RecurrenceStatus) -> Self {
        match item {
            RecurrenceStatus::Criada => Self::AuthenticationPending,
            RecurrenceStatus::Aprovada => Self::Charged,
            RecurrenceStatus::Rejeitada => Self::Failure,
            RecurrenceStatus::Expirada => Self::Failure,
            RecurrenceStatus::Cancelada => Self::Failure,
            RecurrenceStatus::Recebida | RecurrenceStatus::Aceita | RecurrenceStatus::Enviada => {
                Self::Pending
            }
            _ => Self::Pending,
        }
    }
}

fn get_pix_automatico_push_sync_status(
    recurrence_status: &RecurrenceStatus,
    solicitation_status: Option<&RecurrenceStatus>,
) -> AttemptStatus {
    match (recurrence_status, solicitation_status) {
        (RecurrenceStatus::Aprovada, _) => AttemptStatus::Charged,
        (RecurrenceStatus::Rejeitada, _) | (RecurrenceStatus::Expirada, _) => {
            AttemptStatus::Failure
        }
        (RecurrenceStatus::Cancelada, _) => AttemptStatus::Failure,
        (RecurrenceStatus::Recebida, _)
        | (RecurrenceStatus::Enviada, _)
        | (RecurrenceStatus::Aceita, _)
        | (RecurrenceStatus::Unknown, _) => AttemptStatus::Pending,
        (RecurrenceStatus::Criada, None) => AttemptStatus::AuthenticationPending,
        (RecurrenceStatus::Criada, Some(RecurrenceStatus::Criada)) => {
            AttemptStatus::AuthenticationPending
        }
        (RecurrenceStatus::Criada, Some(RecurrenceStatus::Enviada)) => {
            AttemptStatus::AuthenticationPending
        }
        (RecurrenceStatus::Criada, Some(RecurrenceStatus::Recebida)) => {
            AttemptStatus::AuthenticationPending
        }
        (RecurrenceStatus::Criada, Some(RecurrenceStatus::Aceita))
        | (RecurrenceStatus::Criada, Some(RecurrenceStatus::Aprovada)) => {
            AttemptStatus::AuthenticationPending
        }
        (RecurrenceStatus::Criada, Some(RecurrenceStatus::Rejeitada)) => AttemptStatus::Failure,
        (RecurrenceStatus::Criada, Some(RecurrenceStatus::Expirada)) => AttemptStatus::Failure,
        (RecurrenceStatus::Criada, Some(RecurrenceStatus::Cancelada)) => AttemptStatus::Failure,
        (RecurrenceStatus::Criada, Some(RecurrenceStatus::Unknown)) => {
            AttemptStatus::AuthenticationPending
        }
    }
}

impl From<common_types::customers::DocumentKind> for SantanderDocumentKind {
    fn from(item: common_types::customers::DocumentKind) -> Self {
        match item {
            common_types::customers::DocumentKind::Cnpj => Self::Cnpj,
            common_types::customers::DocumentKind::Cpf => Self::Cpf,
            common_types::customers::DocumentKind::Psn
            | common_types::customers::DocumentKind::Other => Self::Cpf,
        }
    }
}

impl From<PixKey> for SantanderPixKeyType {
    fn from(item: PixKey) -> Self {
        match item {
            PixKey::Cpf(_) => Self::Cpf,
            PixKey::Cnpj(_) => Self::Cnpj,
            PixKey::Email(_) => Self::Email,
            PixKey::Phone(_) => Self::Cellular,
            PixKey::EvpToken(_) => Self::Evp,
        }
    }
}

impl From<BoletoDocumentKind> for SantanderBoletoDocumentKind {
    fn from(item: BoletoDocumentKind) -> Self {
        match item {
            BoletoDocumentKind::CommercialInvoice => Self::DuplicataMercantil,
            BoletoDocumentKind::ServiceInvoice => Self::DuplicataServico,
            BoletoDocumentKind::PromissoryNote => Self::NotaPromissoria,
            BoletoDocumentKind::RuralPromissoryNote => Self::NotaPromissoriaRural,
            BoletoDocumentKind::Receipt => Self::Recibo,
            BoletoDocumentKind::InsurancePolicy => Self::ApoliceSeguro,
            BoletoDocumentKind::CreditCardInvoice => Self::BoletoCartaoCredito,
            BoletoDocumentKind::Proposal => Self::BoletoProposta,
            BoletoDocumentKind::DepositOrFunding => Self::BoletoDepositoAporte,
            BoletoDocumentKind::Cheque => Self::Cheque,
            BoletoDocumentKind::DirectPromissoryNote => Self::NotaPromissoriaDireta,
            BoletoDocumentKind::Other => Self::Outros,
        }
    }
}

impl From<router_env::env::Env> for Environment {
    fn from(item: router_env::env::Env) -> Self {
        match item {
            router_env::env::Env::Sandbox
            | router_env::env::Env::Development
            | router_env::env::Env::Integ => Self::Teste,
            router_env::env::Env::Production => Self::Producao,
        }
    }
}

impl<F, T> TryFrom<ResponseRouterData<F, SantanderPaymentsSyncResponse, T, PaymentsResponseData>>
    for RouterData<F, T, PaymentsResponseData>
{
    type Error = error_stack::Report<errors::ConnectorError>;
    fn try_from(
        item: ResponseRouterData<F, SantanderPaymentsSyncResponse, T, PaymentsResponseData>,
    ) -> Result<Self, Self::Error> {
        let response = item.response.clone();

        match response {
            // Journey 3/4
            SantanderPaymentsSyncResponse::PixQRCode(pix_data) => {
                let attempt_status = AttemptStatus::from(pix_data.status.clone());
                match attempt_status {
                    AttemptStatus::Failure => {
                        let response = Err(get_sync_error_response(
                            Box::new(*pix_data),
                            item.http_code,
                            attempt_status,
                        ));
                        Ok(Self {
                            response,
                            ..item.data
                        })
                    }
                    _ => {
                        let connector_metadata = pix_data
                            .pix
                            .as_ref()
                            .and_then(|pix_list| pix_list.first())
                            .map(|pix| {
                                let data = SantanderData {
                                    end_to_end_id: Some(pix.end_to_end_id.clone().expose()),
                                    journey_name: None,
                                    paid_at: (attempt_status == AttemptStatus::Charged)
                                        .then_some(pix.horario),
                                };
                                serde_json::to_value(data)
                                    .change_context(errors::ConnectorError::ParsingFailed)
                            })
                            .transpose()?;
                        // Preserve existing `TransactionResponse` fields and only update `resource_id` and `connector_metadata`
                        let response = match item.data.response.clone() {
                            Ok(PaymentsResponseData::TransactionResponse {
                                redirection_data,
                                mandate_reference,
                                network_txn_id,
                                connector_response_reference_id,
                                incremental_authorization_allowed,
                                authentication_data,
                                charges,
                                ..
                            }) => Ok(PaymentsResponseData::TransactionResponse {
                                resource_id: ResponseId::ConnectorTransactionId(
                                    pix_data.txid.clone(),
                                ),
                                redirection_data,
                                mandate_reference,
                                connector_metadata,
                                network_txn_id,
                                network_txn_link_id: None,
                                connector_response_reference_id,
                                incremental_authorization_allowed,
                                authentication_data,
                                charges,
                                payment_account_reference: None,
                            }),
                            other => other,
                        };

                        Ok(Self {
                            status: AttemptStatus::from(pix_data.status),
                            response,
                            ..item.data
                        })
                    }
                }
            }
            SantanderPaymentsSyncResponse::PixQrWebhook(pix_data) => {
                let has_end_to_end_id = pix_data
                    .pix
                    .first()
                    .map(|pix| !pix.end_to_end_id.clone().expose().is_empty())
                    .unwrap_or(false);
                let attempt_status = if has_end_to_end_id {
                    AttemptStatus::Charged
                } else {
                    AttemptStatus::Failure
                };
                let connector_metadata = pix_data
                    .pix
                    .first()
                    .map(|pix| {
                        let data = SantanderData {
                            end_to_end_id: Some(pix.end_to_end_id.clone().expose()),
                            journey_name: None,
                            paid_at: (attempt_status == AttemptStatus::Charged)
                                .then_some(pix.horario),
                        };
                        serde_json::to_value(data)
                            .change_context(errors::ConnectorError::ParsingFailed)
                    })
                    .transpose()?;

                let txid = pix_data
                    .pix
                    .first()
                    .map(|pix| pix.txid.clone().expose())
                    .ok_or(errors::ConnectorError::MissingRequiredField {
                        field_name: "txid".into(),
                    })?;

                let response = match item.data.response.clone() {
                    Ok(PaymentsResponseData::TransactionResponse {
                        redirection_data,
                        mandate_reference,
                        network_txn_id,
                        connector_response_reference_id,
                        incremental_authorization_allowed,
                        authentication_data,
                        charges,
                        ..
                    }) => Ok(PaymentsResponseData::TransactionResponse {
                        resource_id: ResponseId::ConnectorTransactionId(txid),
                        redirection_data,
                        mandate_reference,
                        connector_metadata,
                        network_txn_id,
                        network_txn_link_id: None,
                        connector_response_reference_id,
                        incremental_authorization_allowed,
                        authentication_data,
                        charges,
                        payment_account_reference: None,
                    }),
                    other => other,
                };

                Ok(Self {
                    status: attempt_status,
                    response,
                    ..item.data
                })
            }
            SantanderPaymentsSyncResponse::PixAutomaticoCobrWebhook(cobr_data) => {
                let entry = cobr_data.cobsr.first().ok_or(
                    errors::ConnectorError::MissingRequiredField {
                        field_name: "cobsr".into(),
                    },
                )?;

                let attempt_status = cobr_webhook_status_to_attempt_status(entry);
                let connector_metadata = entry
                    .pix
                    .as_ref()
                    .and_then(|pix_list| pix_list.first())
                    .map(|pix| {
                        let data = SantanderData {
                            end_to_end_id: Some(pix.end_to_end_id.clone().expose()),
                            journey_name: None,
                            paid_at: (attempt_status == AttemptStatus::Charged)
                                .then_some(pix.horario),
                        };
                        serde_json::to_value(data)
                            .change_context(errors::ConnectorError::ParsingFailed)
                    })
                    .transpose()?;

                Ok(Self {
                    status: attempt_status,
                    response: Ok(PaymentsResponseData::TransactionResponse {
                        resource_id: ResponseId::ConnectorTransactionId(entry.txid.clone()),
                        redirection_data: Box::new(None),
                        mandate_reference: Box::new(None),
                        connector_metadata,
                        network_txn_id: None,
                        network_txn_link_id: None,
                        connector_response_reference_id: Some(entry.id_rec.clone().expose()),
                        incremental_authorization_allowed: None,
                        authentication_data: None,
                        charges: None,
                        payment_account_reference: None,
                    }),
                    ..item.data
                })
            }
            // Journey 1/2
            SantanderPaymentsSyncResponse::PixAutomaticoRecWebhook(rec_data) => {
                let entry =
                    rec_data
                        .recs
                        .first()
                        .ok_or(errors::ConnectorError::MissingRequiredField {
                            field_name: "recs".into(),
                        })?;

                let status = AttemptStatus::from(entry.status.clone());
                let connector_metadata =
                    get_pix_automatico_rec_webhook_connector_metadata(&rec_data)?;

                let mut response = item.data.response.clone();
                if let Ok(PaymentsResponseData::TransactionResponse {
                    resource_id: ref mut rid,
                    connector_response_reference_id: ref mut conn_response_ref_id,
                    connector_metadata: ref mut cm,
                    ..
                }) = response
                {
                    *rid = ResponseId::ConnectorTransactionId(entry.id_rec.clone());
                    *conn_response_ref_id = Some(entry.id_rec.clone());
                    *cm = connector_metadata;
                }

                Ok(Self {
                    status,
                    response,
                    ..item.data
                })
            }
            SantanderPaymentsSyncResponse::PixAutomaticoConsultAndActivateJourney(res) => {
                let status = if matches!(
                    item.data.payment_method_type,
                    Some(enums::PaymentMethodType::PixAutomaticoPush)
                ) {
                    let solicitation_status = res
                        .solicitacao
                        .as_ref()
                        .and_then(|solicitations| solicitations.last())
                        .and_then(|solicitation| solicitation.status.as_ref());
                    get_pix_automatico_push_sync_status(&res.status, solicitation_status)
                } else {
                    AttemptStatus::from(res.status.clone())
                };
                let connector_metadata = if matches!(res.status, RecurrenceStatus::Aprovada) {
                    res.atualizacao
                        .iter()
                        .find(|update| matches!(update.status, Some(RecurrenceStatus::Aprovada)))
                        .map(|update| {
                            let data = SantanderData {
                                end_to_end_id: None,
                                journey_name: res
                                    .ativacao
                                    .as_ref()
                                    .and_then(|activation| activation.tipo_jornada.as_ref())
                                    .map(SantanderJourneyName::from),
                                paid_at: Some(update.data),
                            };
                            serde_json::to_value(data)
                                .change_context(errors::ConnectorError::ParsingFailed)
                        })
                        .transpose()?
                } else {
                    None
                };
                let mut response = item.data.response.clone();
                if let Ok(PaymentsResponseData::TransactionResponse {
                    connector_metadata: ref mut cm,
                    ..
                }) = response
                {
                    *cm = connector_metadata;
                }
                Ok(Self {
                    status,
                    response,
                    ..item.data
                })
            }
            SantanderPaymentsSyncResponse::Boleto(res) => {
                let content = res.content.first();
                let attempt_status = content
                    .map(|data| AttemptStatus::from(data.status.clone()))
                    .unwrap_or(AttemptStatus::AuthenticationPending);
                let connector_metadata = content
                    .filter(|_| {
                        matches!(
                            attempt_status,
                            AttemptStatus::Charged | AttemptStatus::PartialChargedAndChargeable
                        )
                    })
                    .map(|data| {
                        let paid_at = data.payment.date;
                        let data = SantanderData {
                            end_to_end_id: None,
                            journey_name: None,
                            paid_at,
                        };
                        serde_json::to_value(data)
                            .change_context(errors::ConnectorError::ParsingFailed)
                    })
                    .transpose()?;
                let mut response = item.data.response.clone();
                if let Ok(PaymentsResponseData::TransactionResponse {
                    connector_metadata: ref mut cm,
                    ..
                }) = response
                {
                    *cm = connector_metadata;
                }
                Ok(Self {
                    status: attempt_status,
                    response,
                    ..item.data
                })
            }
            // Santander's Billing API sends this notification only after the
            // boleto is paid; unlike a boleto sync response, it has no status.
            SantanderPaymentsSyncResponse::BoletoWebhook(_) => Ok(Self {
                status: AttemptStatus::Charged,
                ..item.data
            }),
            // MIT recurring charge sync (cobr endpoint consultation)
            SantanderPaymentsSyncResponse::PixAutomaticoCobrSync(cobr_data) => {
                let attempt_status = cobr_sync_status_to_attempt_status(&cobr_data);
                let connector_metadata = cobr_data
                    .pix
                    .as_ref()
                    .and_then(|pix_list| pix_list.first())
                    .map(|pix| {
                        let data = SantanderData {
                            end_to_end_id: Some(pix.end_to_end_id.clone().expose()),
                            journey_name: None,
                            paid_at: (attempt_status == AttemptStatus::Charged)
                                .then_some(pix.horario),
                        };
                        serde_json::to_value(data)
                            .change_context(errors::ConnectorError::ParsingFailed)
                    })
                    .transpose()?;
                Ok(Self {
                    status: attempt_status,
                    response: Ok(PaymentsResponseData::TransactionResponse {
                        resource_id: ResponseId::ConnectorTransactionId(cobr_data.txid.clone()),
                        redirection_data: Box::new(None),
                        mandate_reference: Box::new(None),
                        connector_metadata,
                        network_txn_id: None,
                        network_txn_link_id: None,
                        connector_response_reference_id: Some(cobr_data.id_rec.expose()),
                        incremental_authorization_allowed: None,
                        authentication_data: None,
                        charges: None,
                        payment_account_reference: None,
                    }),
                    ..item.data
                })
            }
        }
    }
}

pub fn get_error_response(
    pix_data: Box<SantanderPixQRCodePaymentsResponse>,
    status_code: u16,
    attempt_status: AttemptStatus,
) -> ErrorResponse {
    ErrorResponse {
        code: NO_ERROR_CODE.to_string(),
        message: NO_ERROR_MESSAGE.to_string(),
        reason: None,
        status_code,
        attempt_status: Some(attempt_status),
        connector_transaction_id: Some(pix_data.txid.clone()),
        network_advice_code: None,
        network_decline_code: None,
        network_error_message: None,
        connector_metadata: None,
        connector_response_reference_id: None,
    }
}

pub fn get_sync_error_response(
    pix_data: Box<SantanderPixQRCodeSyncResponse>,
    status_code: u16,
    attempt_status: AttemptStatus,
) -> ErrorResponse {
    ErrorResponse {
        code: NO_ERROR_CODE.to_string(),
        message: NO_ERROR_MESSAGE.to_string(),
        reason: None,
        status_code,
        attempt_status: Some(attempt_status),
        connector_transaction_id: Some(pix_data.txid.clone()),
        connector_response_reference_id: None,
        network_advice_code: None,
        network_decline_code: None,
        network_error_message: None,
        connector_metadata: None,
    }
}

impl<F, T> TryFrom<ResponseRouterData<F, SantanderPaymentsResponse, T, PaymentsResponseData>>
    for RouterData<F, T, PaymentsResponseData>
{
    type Error = error_stack::Report<errors::ConnectorError>;
    fn try_from(
        item: ResponseRouterData<F, SantanderPaymentsResponse, T, PaymentsResponseData>,
    ) -> Result<Self, Self::Error> {
        let response = item.response.clone();
        match response {
            SantanderPaymentsResponse::PixQRCode(pix_data) => {
                let attempt_status = AttemptStatus::from(pix_data.status.clone());
                match attempt_status {
                    AttemptStatus::Failure => {
                        let response = Err(get_error_response(
                            Box::new(*pix_data),
                            item.http_code,
                            attempt_status,
                        ));
                        Ok(Self {
                            response,
                            ..item.data
                        })
                    }
                    _ => {
                        let is_pmt_automatico = matches!(
                            item.data.payment_method_type,
                            Some(enums::PaymentMethodType::PixAutomaticoQr)
                                | Some(enums::PaymentMethodType::PixAutomaticoPush)
                        );
                        let connector_metadata = if !is_pmt_automatico {
                            get_qr_code_data(&item, &pix_data)?
                        } else {
                            None
                        };
                        Ok(Self {
                            status: AttemptStatus::from(pix_data.status.clone()),
                            response: Ok(PaymentsResponseData::TransactionResponse {
                                resource_id: ResponseId::ConnectorTransactionId(
                                    pix_data.txid.clone(),
                                ),
                                redirection_data: Box::new(None),
                                mandate_reference: Box::new(None),
                                connector_metadata,
                                network_txn_id: None,
                                network_txn_link_id: None,
                                connector_response_reference_id: None,
                                incremental_authorization_allowed: None,
                                authentication_data: None,
                                charges: None,
                                payment_account_reference: None,
                            }),
                            ..item.data
                        })
                    }
                }
            }
            SantanderPaymentsResponse::Boleto(boleto_data) => {
                let qr_code_url = if let Some(data) = boleto_data.qr_code_pix.clone() {
                    let qr_image = QrImage::new_from_data(data)
                        .change_context(errors::ConnectorError::ResponseHandlingFailed)?;
                    let url_str = &qr_image.data;
                    Some(
                        Url::parse(url_str)
                            .change_context(errors::ConnectorError::ResponseHandlingFailed)?,
                    )
                } else {
                    None
                };

                let voucher_data = VoucherNextStepData {
                    digitable_line: boleto_data.digitable_line.clone(),
                    barcode: boleto_data.bar_code.clone(),
                    expires_at: None,
                    expiry_date: Some(boleto_data.due_date),
                    reference: boleto_data.nsu_code.clone(),
                    raw_qr_data: boleto_data.qr_code_pix.clone(),
                    entry_date: boleto_data.entry_date.clone(),
                    download_url: None,
                    instructions_url: None,
                    qr_code_url,
                };

                let connector_metadata = Some(voucher_data.encode_to_value())
                    .transpose()
                    .change_context(errors::ConnectorError::ResponseHandlingFailed)?;

                Ok(Self {
                    status: AttemptStatus::AuthenticationPending,
                    response: Ok(PaymentsResponseData::TransactionResponse {
                        resource_id: ResponseId::ConnectorTransactionId(
                            boleto_data.bank_number.clone(),
                        ),
                        redirection_data: Box::new(None),
                        mandate_reference: Box::new(None),
                        connector_metadata,
                        network_txn_id: None,
                        network_txn_link_id: None,
                        connector_response_reference_id: None,
                        incremental_authorization_allowed: None,
                        authentication_data: None,
                        charges: None,
                        payment_account_reference: None,
                    }),
                    ..item.data
                })
            }
            SantanderPaymentsResponse::PixAutomaticoCobr(cobr_data) => {
                // passing is_mit as true since this struct comes only when MITs are triggered
                let attempt_status = cobr_status_to_attempt_status(cobr_data.status.clone(), true);
                Ok(Self {
                    status: attempt_status,
                    response: Ok(PaymentsResponseData::TransactionResponse {
                        resource_id: ResponseId::ConnectorTransactionId(cobr_data.txid.clone()),
                        redirection_data: Box::new(None),
                        mandate_reference: Box::new(Some(MandateReference {
                            connector_mandate_id: Some(cobr_data.id_rec.clone().expose()),
                            payment_method_id: None,
                            mandate_metadata: None,
                            connector_mandate_request_reference_id: Some(cobr_data.txid.clone()),
                        })),
                        connector_metadata: None,
                        network_txn_id: None,
                        network_txn_link_id: None,
                        connector_response_reference_id: None,
                        incremental_authorization_allowed: None,
                        authentication_data: None,
                        charges: None,
                        payment_account_reference: None,
                    }),
                    ..item.data
                })
            }
        }
    }
}

impl<F, T>
    TryFrom<ResponseRouterData<F, SantanderPreAuthorizeVoidResponse, T, PaymentsResponseData>>
    for RouterData<F, T, PaymentsResponseData>
{
    type Error = error_stack::Report<errors::ConnectorError>;

    fn try_from(
        item: ResponseRouterData<F, SantanderPreAuthorizeVoidResponse, T, PaymentsResponseData>,
    ) -> Result<Self, Self::Error> {
        match item.response.clone() {
            SantanderPreAuthorizeVoidResponse::Pix(res) => Ok(Self {
                status: AttemptStatus::from(res.status),
                response: Ok(PaymentsResponseData::TransactionResponse {
                    resource_id: ResponseId::ConnectorTransactionId(res.txid.clone()),
                    redirection_data: Box::new(None),
                    mandate_reference: Box::new(None),
                    connector_metadata: None,
                    network_txn_id: None,
                    network_txn_link_id: None,
                    connector_response_reference_id: None,
                    incremental_authorization_allowed: None,
                    charges: None,
                    authentication_data: None,
                    payment_account_reference: None,
                }),
                ..item.data
            }),
            SantanderPreAuthorizeVoidResponse::PixAutomaticoCobr(res) => Ok(Self {
                status: cobr_status_to_attempt_status(res.status.clone(), true),
                response: Ok(PaymentsResponseData::TransactionResponse {
                    resource_id: ResponseId::ConnectorTransactionId(res.txid.clone()),
                    redirection_data: Box::new(None),
                    mandate_reference: Box::new(None),
                    connector_metadata: None,
                    network_txn_id: None,
                    network_txn_link_id: None,
                    connector_response_reference_id: None,
                    incremental_authorization_allowed: None,
                    charges: None,
                    authentication_data: None,
                    payment_account_reference: None,
                }),
                ..item.data
            }),
            SantanderPreAuthorizeVoidResponse::Boleto(_) => Ok(Self {
                status: AttemptStatus::Voided,
                response: item.data.response,
                ..item.data
            }),
        }
    }
}

impl TryFrom<(&PaymentsCancelRouterData, SantanderMetadataObject)>
    for SantanderBoletoCancelRequest
{
    type Error = Error;
    fn try_from(
        value: (&PaymentsCancelRouterData, SantanderMetadataObject),
    ) -> Result<Self, Self::Error> {
        let boleto_mca_metadata = value
            .1
            .boleto
            .ok_or(errors::ConnectorError::NoConnectorMetaData)?;
        Ok(Self {
            operation: SantanderBoletoCancelOperation::Baixar,
            covenant_code: boleto_mca_metadata.covenant_code.clone(),
            bank_number: value.0.connector_request_reference_id.clone(),
        })
    }
}

impl TryFrom<&PaymentsCancelRouterData> for SantanderPixCancelRequest {
    type Error = Error;
    fn try_from(_value: &PaymentsCancelRouterData) -> Result<Self, Self::Error> {
        Ok(Self {
            status: Some(SantanderVoidStatus::RemovidaPeloUsuarioRecebedor),
        })
    }
}

impl TryFrom<&PaymentsPreAuthorizeCancelRouterData> for SantanderPaymentsCancelRequest {
    type Error = Error;

    fn try_from(item: &PaymentsPreAuthorizeCancelRouterData) -> Result<Self, Self::Error> {
        let santander_mca_metadata = SantanderMetadataObject::try_from(&item.connector_meta_data)?;

        match item.payment_method {
            enums::PaymentMethod::BankTransfer => match item.payment_method_type {
                Some(enums::PaymentMethodType::PixQr) => {
                    let pix_req = SantanderPixCancelRequest::try_from(item)?;
                    Ok(Self::PixQR(pix_req))
                }
                Some(enums::PaymentMethodType::PixAutomaticoPush)
                | Some(enums::PaymentMethodType::PixAutomaticoQr) => Ok(Self::PixAutomaticoCobr(
                    SantanderPixAutomaticoCobrCancelRequest {
                        status: SantanderPixAutomaticoCobrCancelStatus::Cancelada,
                    },
                )),
                _ => Err(errors::ConnectorError::NotSupported {
                    message: format!(
                        "Pre-authorization Cancel for Payment method {}",
                        item.payment_method
                    ),
                    connector: "Santander".into(),
                }
                .into()),
            },
            enums::PaymentMethod::Voucher => {
                let boleto_req =
                    SantanderBoletoCancelRequest::try_from((item, santander_mca_metadata))?;
                Ok(Self::Boleto(boleto_req))
            }
            _ => Err(errors::ConnectorError::NotSupported {
                message: format!(
                    "Pre-authorization Cancel for Payment method {}",
                    item.payment_method
                ),
                connector: "Santander".into(),
            }
            .into()),
        }
    }
}

impl
    TryFrom<(
        &PaymentsPreAuthorizeCancelRouterData,
        SantanderMetadataObject,
    )> for SantanderBoletoCancelRequest
{
    type Error = Error;
    fn try_from(
        value: (
            &PaymentsPreAuthorizeCancelRouterData,
            SantanderMetadataObject,
        ),
    ) -> Result<Self, Self::Error> {
        let boleto_mca_metadata = value
            .1
            .boleto
            .ok_or(errors::ConnectorError::NoConnectorMetaData)?;
        Ok(Self {
            operation: SantanderBoletoCancelOperation::Baixar,
            covenant_code: boleto_mca_metadata.covenant_code.clone(),
            bank_number: value.0.connector_request_reference_id.clone(),
        })
    }
}

impl TryFrom<&PaymentsPreAuthorizeCancelRouterData> for SantanderPixCancelRequest {
    type Error = Error;
    fn try_from(_value: &PaymentsPreAuthorizeCancelRouterData) -> Result<Self, Self::Error> {
        Ok(Self {
            status: Some(SantanderVoidStatus::RemovidaPeloUsuarioRecebedor),
        })
    }
}

fn get_qr_code_data<F, T>(
    item: &ResponseRouterData<F, SantanderPaymentsResponse, T, PaymentsResponseData>,
    pix_data: &SantanderPixQRCodePaymentsResponse,
) -> CustomResult<Option<Value>, errors::ConnectorError> {
    // Scheduled type Pix QR Code Response already has a formed emv string data for QR Code
    // HS doesnt need to create it
    if let Some(data) = pix_data.pix_copia_e_cola.clone() {
        return convert_pix_data_to_value(data, Some(ExpiryType::Scheduled));
    }

    let santander_mca_metadata = SantanderMetadataObject::try_from(&item.data.connector_meta_data)?;

    let pix_mca_metadata = santander_mca_metadata
        .pix_qr
        .ok_or(errors::ConnectorError::NoConnectorMetaData)?;

    let response = pix_data.clone();

    let merchant_city = pix_mca_metadata.merchant_city.as_str();

    let merchant_name = pix_mca_metadata.merchant_name.as_str();

    let amount_i64 = StringMajorUnitForConnector
        .convert_back(response.valor.original, enums::Currency::BRL)
        .change_context(errors::ConnectorError::ResponseHandlingFailed)?
        .get_amount_as_i64();

    let amount_string = amount_i64.to_string();
    let amount = amount_string.as_str();

    let location = pix_data
        .location
        .clone()
        .ok_or(errors::ConnectorError::ResponseHandlingFailed)?;

    let dynamic_pix_code = generate_emv_string(
        merchant_city,
        amount,
        item.data.get_billing_country()?,
        merchant_name,
        pix_data.txid.clone(),
        location,
    )?;

    let variant = if pix_data.pix_copia_e_cola.is_some() {
        Some(ExpiryType::Scheduled)
    } else {
        Some(ExpiryType::Immediate)
    };

    convert_pix_data_to_value(dynamic_pix_code, variant)
}

fn convert_pix_data_to_value(
    data: String,
    variant: Option<ExpiryType>,
) -> CustomResult<Option<Value>, errors::ConnectorError> {
    let image_data = QrImage::new_from_data(data.clone())
        .change_context(errors::ConnectorError::ResponseHandlingFailed)?;

    let image_data_url = Url::parse(image_data.data.clone().as_str())
        .change_context(errors::ConnectorError::ResponseHandlingFailed)?;

    let qr_code_info = QrCodeInformation::QrCodeUrl {
        image_data_url: image_data_url.clone(),
        qr_code_url: Some(image_data_url),
        display_to_timestamp: None,
        expiry_type: variant,
        raw_qr_data: Some(data),
    };

    Some(qr_code_info.encode_to_value())
        .transpose()
        .change_context(errors::ConnectorError::ResponseHandlingFailed)
}

impl<F> TryFrom<&SantanderRouterData<&RefundsRouterData<F>>> for SantanderRefundRequest {
    type Error = error_stack::Report<errors::ConnectorError>;
    fn try_from(item: &SantanderRouterData<&RefundsRouterData<F>>) -> Result<Self, Self::Error> {
        Ok(Self {
            valor: item.amount.to_owned(),
        })
    }
}

impl From<SantanderRefundStatus> for enums::RefundStatus {
    fn from(item: SantanderRefundStatus) -> Self {
        match item {
            SantanderRefundStatus::Devolvido => Self::Success,
            SantanderRefundStatus::NaoRealizado => Self::Failure,
            SantanderRefundStatus::EmProcessamento => Self::Pending,
        }
    }
}

impl<F> TryFrom<RefundsResponseRouterData<F, SantanderRefundResponse>> for RefundsRouterData<F> {
    type Error = error_stack::Report<errors::ConnectorError>;
    fn try_from(
        item: RefundsResponseRouterData<F, SantanderRefundResponse>,
    ) -> Result<Self, Self::Error> {
        Ok(Self {
            response: Ok(RefundsResponseData {
                connector_refund_id: item.response.rtr_id.clone().expose(),
                refund_status: enums::RefundStatus::from(item.response.status),
            }),
            ..item.data
        })
    }
}

impl TryFrom<&PaymentsUpdatePostConfirmRouterData> for SantanderPaymentRequest {
    type Error = Error;
    fn try_from(value: &PaymentsUpdatePostConfirmRouterData) -> Result<Self, Self::Error> {
        match value.payment_method_type {
            Some(common_enums::PaymentMethodType::PixQr) => {
                let pix_qr = SantanderPixQRPaymentRequest::try_from(value)?;
                Ok(Self::PixQR(Box::new(pix_qr)))
            }
            Some(common_enums::PaymentMethodType::Boleto) => {
                let boleto = SantanderBoletoPaymentRequest::try_from(value)?;
                Ok(Self::Boleto(Box::new(boleto)))
            }
            _ => Err(errors::ConnectorError::NotImplemented(
                crate::utils::get_unimplemented_payment_method_error_message("Santander"),
            ))?,
        }
    }
}

impl TryFrom<&PaymentsUpdatePostConfirmRouterData> for SantanderBoletoPaymentRequest {
    type Error = Error;

    fn try_from(value: &PaymentsUpdatePostConfirmRouterData) -> Result<Self, Self::Error> {
        let feature_metadata = value.request.feature_metadata.clone();

        let santander_mca_metadata = SantanderMetadataObject::try_from(&value.connector_meta_data)?;

        let boleto_mca_metadata = santander_mca_metadata
            .boleto
            .ok_or(errors::ConnectorError::NoConnectorMetaData)?;

        let due_date = feature_metadata
            .as_ref()
            .and_then(|fm| fm.boleto_additional_details.as_ref())
            .and_then(|details| details.due_date);

        let due_date_str = due_date
            .map(|dt| format_as_date_only(Some(dt)))
            .transpose()?;

        let covenant_code = feature_metadata
            .clone()
            .and_then(|data| data.get_optional_boleto_covenant_code())
            .or(Some(boleto_mca_metadata.covenant_code.clone()));

        let (
            (beneficiary, discount, document_kind),
            (fine_percentage, fine_quantity_days, interest_percentage, iof_percentage),
            (protest_type, protest_quantity_days, write_off_quantity_days),
            (
                payment_type,
                value_type,
                parcels_quantity,
                min_value_or_percentage,
                max_value_or_percentage,
            ),
        ) = get_boleto_additional_fields_from_connector_metadata(feature_metadata.clone());

        let nominal_value = value
            .request
            .amount
            .map(|amount| {
                StringMajorUnitForConnector
                    .convert(amount, enums::Currency::BRL)
                    .change_context(errors::ConnectorError::ParsingFailed)
            })
            .transpose()?;

        let client_number = value.request.merchant_order_reference_id.clone();
        let participant_code = value.request.merchant_order_reference_id.clone();

        let customer_document = value
            .request
            .customer_document_details
            .as_ref()
            .or(value.customer_document_details.as_ref())
            .map(|customer_document_details| {
                let document_type = match customer_document_details.document_type {
                    common_types::customers::DocumentKind::Cpf => Ok(SantanderDocumentKind::Cpf),
                    common_types::customers::DocumentKind::Cnpj => Ok(SantanderDocumentKind::Cnpj),
                    common_types::customers::DocumentKind::Psn
                    | common_types::customers::DocumentKind::Other => {
                        Err(errors::ConnectorError::NotSupported {
                            message: "Only CPF and CNPJ documents are supported for Santander"
                                .to_string(),
                            connector: "Santander".into(),
                        })
                    }
                }?;
                Ok::<_, Error>((
                    Some(document_type),
                    Some(customer_document_details.document_number.clone()),
                ))
            })
            .transpose()?
            .unwrap_or((None, None));

        let payer = value.request.billing_address.as_ref().and_then(|address| {
            let name = address.get_optional_full_name()?;
            let (document_type, document_number) = customer_document.clone();
            let line1 = address.line1.clone()?;
            let line2 = address.line2.clone();
            let city = address.city.clone()?;
            let state = address.state.clone()?;
            let zip = address.zip.clone()?;
            let address = Some(Secret::new(
                [
                    Some(line1.peek().as_str()),
                    line2.as_ref().map(|l| l.peek().as_str()),
                ]
                .into_iter()
                .flatten()
                .collect::<Vec<&str>>()
                .join(" "),
            ));
            Some(Payer {
                name,
                document_type,
                document_number,
                address,
                neighborhood: line2,
                city: Some(Secret::new(city)),
                state: Some(state),
                zip_code: Some(zip),
            })
        });

        let key = feature_metadata.as_ref().and_then(|data| {
            let (key_type, value) = data.get_boleto_pix_key_and_value();
            key_type.map(|key_type| Key {
                key_type: Some(key_type.into()),
                dict_key: value,
            })
        });

        Ok(Self {
            bank_number: Some(value.connector_request_reference_id.clone()),
            covenant_code,
            environment: None,
            due_date: due_date_str,
            nsu_code: None,
            nsu_date: None,
            client_number,
            issue_date: None,
            nominal_value,
            participant_code,
            payer,
            beneficiary,
            document_kind,
            discount,
            fine_percentage,
            fine_quantity_days,
            interest_percentage,
            deduction_value: None,
            protest_type,
            protest_quantity_days,
            write_off_quantity_days,
            payment_type,
            parcels_quantity,
            value_type,
            min_value_or_percentage,
            max_value_or_percentage,
            iof_percentage,
            sharing: None,
            key,
            tx_id: None,
            messages: None,
        })
    }
}

impl TryFrom<&PaymentsUpdatePostConfirmRouterData> for SantanderPixQRPaymentRequest {
    type Error = Error;

    fn try_from(value: &PaymentsUpdatePostConfirmRouterData) -> Result<Self, Self::Error> {
        match value.payment_method_type {
            Some(common_enums::PaymentMethodType::PixQr) => {
                let calendar = match &value
                    .request
                    .feature_metadata
                    .as_ref()
                    .and_then(|f| f.pix_additional_details.as_ref())
                {
                    Some(api_models::payments::PixAdditionalDetails::Immediate(val)) => {
                        let cal = SantanderPixRequestCalendar::Immediate(
                            SantanderPixImmediateCalendarRequest {
                                expiracao: val.time,
                            },
                        );
                        Some(cal)
                    }
                    Some(api_models::payments::PixAdditionalDetails::Scheduled(val)) => {
                        let cal = SantanderPixRequestCalendar::Scheduled(
                            SantanderPixDueDateCalendarRequest {
                                data_de_vencimento: format_as_date_only(Some(val.date))?,
                                validade_apos_vencimento: val.validity_after_expiration,
                            },
                        );
                        Some(cal)
                    }
                    None => None,
                };

                let (cpf, cnpj) = value
                    .request
                    .customer_document_details
                    .as_ref()
                    .map(|customer_document_details| {
                        match customer_document_details.document_type {
                            common_types::customers::DocumentKind::Cpf => (
                                Some(customer_document_details.document_number.clone()),
                                None,
                            ),
                            common_types::customers::DocumentKind::Cnpj => (
                                None,
                                Some(customer_document_details.document_number.clone()),
                            ),
                            common_types::customers::DocumentKind::Psn
                            | common_types::customers::DocumentKind::Other => (
                                Some(customer_document_details.document_number.clone()),
                                None,
                            ),
                        }
                    })
                    .unwrap_or((None, None));

                let debtor_from_address =
                    value
                        .request
                        .billing_address
                        .as_ref()
                        .map(|address| SantanderDebtor {
                            cnpj: cnpj.clone(),
                            nome: address.get_optional_full_name(),
                            logradouro: address.line1.clone().map(|line1| {
                                address.line2.clone().map_or(line1.clone(), |line2| {
                                    Secret::new(format!("{} {}", line1.peek(), line2.peek()))
                                })
                            }),
                            cidade: address.city.clone().map(Secret::new),
                            uf: address.state.clone(),
                            cep: address.zip.clone(),
                            cpf: cpf.clone(),
                        });

                let debtor = debtor_from_address.or_else(|| {
                    (cpf.is_some() || cnpj.is_some()).then_some(SantanderDebtor {
                        cnpj,
                        nome: None,
                        logradouro: None,
                        cidade: None,
                        uf: None,
                        cep: None,
                        cpf,
                    })
                });

                let chave = value
                    .request
                    .feature_metadata
                    .clone()
                    .and_then(|data| data.get_pix_key_and_value().1);

                let info_adicionais = value
                    .request
                    .metadata
                    .as_ref()
                    .and_then(|m| m.as_object())
                    .map(|m| {
                        m.iter()
                            .map(|(k, v)| SantanderAdditionalInfo {
                                nome: k.clone().into(),
                                valor: v.as_str().unwrap_or_default().to_string(),
                            })
                            .collect::<Vec<_>>()
                    });

                if let Some(ref info_list) = info_adicionais {
                    for info in info_list {
                        let nome_str: &str = &info.nome.clone().expose();
                        let valor_str: &str = &info.valor;
                        if nome_str.len() > 50 {
                            return Err(errors::ConnectorError::MaxFieldLengthViolated {
                                connector: "Santander".to_string(),
                                field_name: "metadata.key".to_string(),
                                max_length: 50,
                                received_length: nome_str.len(),
                            }
                            .into());
                        }
                        if valor_str.len() > 150 {
                            return Err(errors::ConnectorError::MaxFieldLengthViolated {
                                connector: "Santander".to_string(),
                                field_name: "metadata.value".to_string(),
                                max_length: 150,
                                received_length: valor_str.len(),
                            }
                            .into());
                        }
                    }
                }

                let (solicitacao_pagador, solicitacao_source) =
                    if let Some(description) = value.request.description.clone() {
                        (Some(description), "description")
                    } else if let Some(statement_descriptor) = value
                        .request
                        .billing_descriptor
                        .as_ref()
                        .and_then(|descriptor| descriptor.statement_descriptor.clone())
                    {
                        (Some(statement_descriptor), "statement_descriptor")
                    } else {
                        (None, "")
                    };

                if let Some(ref solicitacao) = solicitacao_pagador {
                    if solicitacao.len() > 140 {
                        return Err(errors::ConnectorError::MaxFieldLengthViolated {
                            connector: "Santander".to_string(),
                            field_name: solicitacao_source.to_string(),
                            max_length: 140,
                            received_length: solicitacao.len(),
                        }
                        .into());
                    }
                }

                Ok(Self {
                    calendario: calendar,
                    devedor: debtor,
                    valor: value
                        .request
                        .amount
                        .map(|amount| {
                            StringMajorUnitForConnector
                                .convert(amount, enums::Currency::BRL)
                                .change_context(errors::ConnectorError::ParsingFailed)
                                .map(|original| SantanderValue { original })
                        })
                        .transpose()?,
                    chave,
                    solicitacao_pagador,
                    info_adicionais,
                })
            }
            _ => Err(errors::ConnectorError::NotImplemented(
                crate::utils::get_unimplemented_payment_method_error_message("Santander"),
            ))?,
        }
    }
}

impl<F>
    TryFrom<
        ResponseRouterData<
            F,
            SantanderUpdateResponse,
            PaymentsUpdatePostConfirmData,
            PaymentsResponseData,
        >,
    > for RouterData<F, PaymentsUpdatePostConfirmData, PaymentsResponseData>
where
    F: Clone,
{
    type Error = error_stack::Report<errors::ConnectorError>;
    fn try_from(
        item: ResponseRouterData<
            F,
            SantanderUpdateResponse,
            PaymentsUpdatePostConfirmData,
            PaymentsResponseData,
        >,
    ) -> Result<Self, Self::Error> {
        let status = if (200..300).contains(&item.http_code) {
            common_enums::PaymentResourceUpdateStatus::Success
        } else {
            common_enums::PaymentResourceUpdateStatus::Failure
        };
        match item.response {
            SantanderUpdateResponse::Pix(_) => Ok(Self {
                response: Ok(PaymentsResponseData::PaymentResourceUpdateResponse { status }),
                ..item.data
            }),
            SantanderUpdateResponse::Boleto(_) => Ok(Self {
                response: Ok(PaymentsResponseData::PaymentResourceUpdateResponse { status }),
                ..item.data
            }),
        }
    }
}

pub fn get_qr_code_type(metadata: Option<Value>) -> Option<ExpiryType> {
    let qr_data_santander: Option<QrCodeInformation> =
        metadata.and_then(|qr_code_data| qr_code_data.parse_value("QrDataUrlSantander").ok());

    match qr_data_santander {
        Some(QrCodeInformation::QrCodeUrl { expiry_type, .. }) => expiry_type,
        _ => None,
    }
}

pub fn format_as_date_only(
    date_time: Option<time::PrimitiveDateTime>,
) -> Result<String, errors::ConnectorError> {
    let dt = date_time.ok_or(errors::ConnectorError::MissingRequiredField {
        field_name: "due_date".into(),
    })?;

    let format = time::macros::format_description!("[year]-[month]-[day]");
    dt.format(&format)
        .map_err(|_| errors::ConnectorError::ParsingFailed)
}

impl From<BeneficiaryDetails> for Beneficiary {
    fn from(b: BeneficiaryDetails) -> Self {
        Self {
            name: b.name.map(Secret::new),
            document_type: b.document_type.map(Into::into),
            document_number: b.document_number.map(Secret::new),
        }
    }
}

impl From<SantanderPaymentDiscountRules> for Discount {
    fn from(rules: SantanderPaymentDiscountRules) -> Self {
        let mut tiers = rules.tiers.into_iter();
        let map_tier = |tier: DiscountTier| -> DiscountObject {
            DiscountObject {
                value: tier.amount,
                limit_date: tier.end_date,
            }
        };
        Self {
            discount_type: SantanderDiscountType::from(rules.discount_type.unwrap_or_default()),
            discount_one: tiers.next().map(map_tier),
            discount_two: tiers.next().map(map_tier),
            discount_three: tiers.next().map(map_tier),
        }
    }
}

impl From<DiscountType> for SantanderDiscountType {
    fn from(value: DiscountType) -> Self {
        match value {
            DiscountType::Standard => Self::Isento,
            DiscountType::FixedDate => Self::ValorDataFixa,
            DiscountType::DailyCalendar => Self::ValorDiaCorrido,
            DiscountType::DailyBusiness => Self::ValorDiaUtil,
        }
    }
}

impl From<ProtestType> for SantanderProtestType {
    fn from(value: ProtestType) -> Self {
        match value {
            ProtestType::Disabled => Self::SemProtesto,
            ProtestType::CalendarDays => Self::DiasCorridos,
            ProtestType::BusinessDays => Self::DiasUteis,
            ProtestType::ContractDefault => Self::CadastroConvenio,
        }
    }
}

impl From<CalculationType> for SantanderValueType {
    fn from(calc_type: CalculationType) -> Self {
        match calc_type {
            CalculationType::Percentage => Self::Percentual,
            CalculationType::FlatAmount => Self::Valor,
        }
    }
}

impl From<BoletoPaymentTypeConstraints> for SantanderBoletoPaymentType {
    fn from(internal_type: BoletoPaymentTypeConstraints) -> Self {
        match internal_type {
            BoletoPaymentTypeConstraints::FixedAmount => Self::Registro,
            BoletoPaymentTypeConstraints::FlexibleAmount(_) => Self::Divergente,
            BoletoPaymentTypeConstraints::Installment(_) => Self::Parcial,
        }
    }
}

fn get_boleto_additional_fields_from_connector_metadata(
    metadata: Option<FeatureMetadata>,
) -> BoletoAdditionalFields {
    metadata
        .and_then(|m| m.boleto_additional_details)
        .map(|b| {
            let fine = b.penalties.as_ref().and_then(|p| p.fixed_penalty.as_ref());
            let fine_quantity_days = fine.and_then(|f| f.grace_period_days.map(|d| d.to_string()));
            let fine_percentage = fine.and_then(|f| f.value.clone());

            let (interest_percentage, iof_percentage) = b
                .penalties
                .as_ref()
                .and_then(|p| p.interest.as_ref())
                .map(|i| (i.interest_percentage.clone(), i.iof_percentage.clone()))
                .unwrap_or((None, None));

            let protest = b
                .collection_actions
                .as_ref()
                .and_then(|c| c.legal_protest.as_ref());

            let beneficiary = b.beneficiary.map(Beneficiary::from);
            let discount = b.discount_rules.map(Discount::from);
            let protest_type = protest.and_then(|p| {
                p.protest_type
                    .as_ref()
                    .map(|pt| SantanderProtestType::from(pt.clone()))
            });
            let write_off_quantity_days = b
                .collection_actions
                .as_ref()
                .and_then(|c| c.auto_write_off_days.map(|d| d.to_string()));
            let protest_quantity_days =
                protest.and_then(|p| p.days_after_due_date.map(|d| d.to_string()));
            let document_kind = b.document_kind.map(SantanderBoletoDocumentKind::from);

            let (
                payment_type,
                value_type,
                parcels_quantity,
                min_value_or_percentage,
                max_value_or_percentage,
            ) = match b.payment_constraints {
                Some(ref constraints) => match constraints {
                    BoletoPaymentTypeConstraints::FixedAmount => (
                        Some(SantanderBoletoPaymentType::from(constraints.clone())),
                        None,
                        None,
                        None,
                        None,
                    ),
                    BoletoPaymentTypeConstraints::FlexibleAmount(ref details) => (
                        Some(SantanderBoletoPaymentType::from(constraints.clone())),
                        details
                            .value_type
                            .as_ref()
                            .map(|vt| SantanderValueType::from(vt.clone())),
                        None,
                        details.min_value.clone(),
                        details.max_value.clone(),
                    ),
                    BoletoPaymentTypeConstraints::Installment(ref details) => (
                        Some(SantanderBoletoPaymentType::from(constraints.clone())),
                        details
                            .value_type
                            .as_ref()
                            .map(|vt| SantanderValueType::from(vt.clone())),
                        details.max_partial_payments,
                        None,
                        None,
                    ),
                },
                None => (None, None, None, None, None),
            };

            (
                (beneficiary, discount, document_kind),
                (
                    fine_percentage,
                    fine_quantity_days,
                    interest_percentage,
                    iof_percentage,
                ),
                (protest_type, protest_quantity_days, write_off_quantity_days),
                (
                    payment_type,
                    value_type,
                    parcels_quantity,
                    min_value_or_percentage,
                    max_value_or_percentage,
                ),
            )
        })
        .unwrap_or_default()
}

impl
    TryFrom<(
        &SantanderRouterData<
            &RouterData<SetupMandate, SetupMandateRequestData, PaymentsResponseData>,
        >,
        Option<StringMajorUnit>,
        Option<StringMajorUnit>,
    )> for SantanderSetupMandateRequest
{
    type Error = error_stack::Report<errors::ConnectorError>;

    fn try_from(
        value: (
            &SantanderRouterData<
                &RouterData<SetupMandate, SetupMandateRequestData, PaymentsResponseData>,
            >,
            Option<StringMajorUnit>,
            Option<StringMajorUnit>,
        ),
    ) -> Result<Self, Self::Error> {
        let item = value.0.router_data;
        let fixed_rec_amount = value.1;
        let min_rec_amount = value.2;
        let pix_automatico_meta = item
            .request
            .feature_metadata
            .as_ref()
            .and_then(|metadata| metadata.pix_automatico_additional_details.as_ref())
            .ok_or(errors::ConnectorError::MissingRequiredField {
                field_name: "feature_metadata.pix_automatico_additional_details".into(),
            })?;

        let (retry_policy, mandate_details) = match pix_automatico_meta {
            api_models::payments::PixAutomaticoAdditionalDetails::PixAutomaticoPush(push) => {
                (&push.retry_policy, &push.mandate_details)
            }
            api_models::payments::PixAutomaticoAdditionalDetails::PixAutomaticoQr(qr) => {
                (&qr.retry_policy, &qr.mandate_details)
            }
            api_models::payments::PixAutomaticoAdditionalDetails::PixAutomaticoMit(_) => {
                return Err(errors::ConnectorError::MissingRequiredField {
                    field_name:
                        "feature_metadata.pix_automatico_additional_details (expected CIT flow)"
                            .into(),
                })?;
            }
        };

        let contrato = item.request.merchant_order_reference_id.clone().ok_or(
            errors::ConnectorError::MissingRequiredField {
                field_name: "merchant_order_reference_id".into(),
            },
        )?;

        let politica_retentativa = if retry_policy.unwrap_or(false) {
            RetryPolicy::Permite3r7d
        } else {
            RetryPolicy::NaoPermite
        };

        let billing_full_name = item.get_optional_billing_full_name();
        let request_customer_name = item.request.customer_name.clone();
        let customer_name = billing_full_name
            .clone()
            .or(request_customer_name.clone())
            .ok_or(errors::ConnectorError::MissingRequiredField {
                field_name:
                    "billing.address.first_name or billing.address.last_name or customer.name"
                        .into(),
            })?;

        let (cpf, cnpj) = item
            .customer_document_details
            .as_ref()
            .map(|details| match details.document_type {
                common_types::customers::DocumentKind::Cpf => {
                    (Some(details.document_number.clone()), None)
                }
                common_types::customers::DocumentKind::Cnpj => {
                    (None, Some(details.document_number.clone()))
                }
                common_types::customers::DocumentKind::Psn
                | common_types::customers::DocumentKind::Other => {
                    (Some(details.document_number.clone()), None)
                }
            })
            .ok_or(errors::ConnectorError::MissingRequiredField {
                field_name: "customer.document_details".into(),
            })?;

        let objeto =
            item.description
                .clone()
                .ok_or(errors::ConnectorError::MissingRequiredField {
                    field_name: "description".into(),
                })?;

        if objeto.len() > 35 {
            return Err(errors::ConnectorError::MaxFieldLengthViolated {
                connector: "Santander".to_string(),
                field_name: "description".to_string(),
                max_length: 35,
                received_length: objeto.len(),
            }
            .into());
        }

        let loc = item
            .session_token
            .as_ref()
            .and_then(|token| token.parse::<i64>().ok());

        let current_date = common_utils::date_time::now().date();

        let data_inicial = match mandate_details.as_ref().and_then(|md| md.start_date) {
            Some(start_date) => {
                // Validate that start_date is not before current date
                if start_date.date() < current_date {
                    return Err(errors::ConnectorError::InvalidDataFormat {
                        field_name: "mandate_details.start_date".into(),
                    }
                    .into());
                }
                format_as_date_only(Some(start_date))?
            }
            None => current_date
                .format(&time::macros::format_description!("[year]-[month]-[day]"))
                .change_context(errors::ConnectorError::DateFormattingFailed)?,
        };

        let data_final = mandate_details
            .as_ref()
            .and_then(|md| md.end_date)
            .map(|end_date| {
                // Validate that end_date is not before current date
                if end_date.date() < current_date {
                    return Err(errors::ConnectorError::InvalidDataFormat {
                        field_name: "mandate_details.end_date".into(),
                    });
                }
                format_as_date_only(Some(end_date))
            })
            .transpose()?;

        let periodicidade = mandate_details
            .as_ref()
            .and_then(|md| md.periodicity.as_ref())
            .map(|p| Periodicidade::from(p.clone()))
            .unwrap_or(Periodicidade::Semanal);

        // either of valor_rec or valor_minimo_recebedor can be passed at one time, not both
        let valor = match (fixed_rec_amount, min_rec_amount.as_ref()) {
            (Some(fixed_amount), None) => Some(RecurrenceValue {
                valor_rec: Some(fixed_amount),
                valor_minimo_recebedor: None,
            }),
            (None, Some(_)) => Some(RecurrenceValue {
                valor_rec: None,
                valor_minimo_recebedor: min_rec_amount,
            }),
            (None, None) => None,
            (Some(_), Some(_)) => {
                return Err(errors::ConnectorError::InvalidDataFormat {
                    field_name: "mandate_details.fixed_recurring_amount & mandate_details.min_recurring_amount cannot be present at the same time".into(),
                }
                .into());
            }
        };

        let is_immediate = item
            .request
            .feature_metadata
            .as_ref()
            .and_then(|f| f.pix_additional_details.as_ref())
            .map(|pix_details| {
                matches!(
                    pix_details,
                    api_models::payments::PixAdditionalDetails::Immediate(_)
                )
            })
            .unwrap_or(false);

        let is_journey_3 = if is_immediate {
            item.request.payment_method_type == Some(enums::PaymentMethodType::PixAutomaticoQr)
                && item.request.amount > 0
        } else {
            false
        };

        // pass ativacao only when Journey 4
        let ativacao = if is_journey_3 {
            Some(RecurrenceActivation {
                dados_jornada: Some(JourneyData {
                    txid: item.connector_request_reference_id.clone(),
                }),
            })
        } else {
            None
        };

        Ok(Self {
            vinculo: RecurrenceLink {
                contrato,
                devedor: RecurrenceDebtor {
                    cpf,
                    cnpj,
                    nome: customer_name,
                },
                objeto,
            },
            calendario: RecurrenceCalendar {
                data_inicial,
                periodicidade,
                data_final,
            },
            politica_retentativa,
            loc,
            valor,
            ativacao,
        })
    }
}

impl<F>
    TryFrom<
        ResponseRouterData<
            F,
            SantanderSetupMandateResponse,
            SetupMandateRequestData,
            PaymentsResponseData,
        >,
    > for RouterData<F, SetupMandateRequestData, PaymentsResponseData>
{
    type Error = error_stack::Report<errors::ConnectorError>;

    fn try_from(
        item: ResponseRouterData<
            F,
            SantanderSetupMandateResponse,
            SetupMandateRequestData,
            PaymentsResponseData,
        >,
    ) -> Result<Self, Self::Error> {
        Ok(Self {
            status: AttemptStatus::from(item.response.status.clone()),
            response: Ok(PaymentsResponseData::TransactionResponse {
                resource_id: ResponseId::ConnectorTransactionId(
                    item.data.connector_request_reference_id.clone(),
                ),
                redirection_data: Box::new(None),
                mandate_reference: Box::new(Some(MandateReference {
                    connector_mandate_id: Some(item.response.id_rec.expose()),
                    payment_method_id: None,
                    mandate_metadata: get_pix_automatico_cit_mandate_metadata(
                        item.data.request.feature_metadata.as_ref(),
                    )?,
                    connector_mandate_request_reference_id: None,
                })),
                connector_metadata: None,
                network_txn_id: None,
                network_txn_link_id: None,
                connector_response_reference_id: None,
                incremental_authorization_allowed: None,
                charges: None,
                authentication_data: None,
                payment_account_reference: None,
            }),
            ..item.data
        })
    }
}

impl TryFrom<&PaymentsPushNotificationRouterData> for SantanderPostProcessingStepRequest {
    type Error = Error;
    fn try_from(value: &PaymentsPushNotificationRouterData) -> Result<Self, Self::Error> {
        match &value.request.payment_method_data {
            Some(PaymentMethodData::BankTransfer(bank_transfer_data)) => {
                match bank_transfer_data.as_ref() {
                    BankTransferData::PixAutomaticoPush { .. } => {
                        let solicitation_request =
                            SantanderPixAutomaticSolicitationRequest::try_from(value)?;
                        Ok(Self::PixAutomaticoPush(solicitation_request))
                    }
                    // For PixAutomaticoQr, since there are no additional details needed in the request body,it should be null
                    BankTransferData::PixAutomaticoQr {} => Ok(Self::PixAutomaticoQr()),
                    _ => Err(errors::ConnectorError::NotImplemented(
                        crate::utils::get_unimplemented_payment_method_error_message("Santander"),
                    ))?,
                }
            }
            _ => Err(errors::ConnectorError::NotImplemented(
                crate::utils::get_unimplemented_payment_method_error_message("Santander"),
            ))?,
        }
    }
}
impl TryFrom<&PaymentsPushNotificationRouterData> for SantanderPixAutomaticSolicitationRequest {
    type Error = Error;

    fn try_from(item: &PaymentsPushNotificationRouterData) -> Result<Self, Self::Error> {
        // Extract expiration time from feature_metadata using the helper function
        let expiry_time_seconds = item
            .request
            .feature_metadata
            .as_ref()
            .ok_or(errors::ConnectorError::MissingRequiredField {
                field_name: "feature_metadata".into(),
            })?
            .get_pix_automatico_push_expiry_time()
            .change_context(errors::ConnectorError::ParsingFailed)
            .attach_printable("Failed to get pix_automatico_push expiry time")?;

        let expiry_seconds = i64::from(expiry_time_seconds);
        let offset_datetime = common_utils::date_time::now()
            .assume_utc()
            .checked_add(time::Duration::seconds(expiry_seconds))
            .ok_or(errors::ConnectorError::ParsingFailed)?;

        // Format as ISO 8601 with Z timezone: YYYY-MM-ddTHH:mm:ss.SSSZ
        let data_expiracao_solicitacao = offset_datetime
            .format(&time::macros::format_description!(
                "[year]-[month]-[day]T[hour]:[minute]:[second].[subsecond digits:3]Z"
            ))
            .change_context(errors::ConnectorError::DateFormattingFailed)?;

        // Extract bank transfer data for PixAutomaticoPush
        let bank_transfer_data = match &item.request.payment_method_data {
            Some(PaymentMethodData::BankTransfer(boxed_data)) => match boxed_data.as_ref() {
                BankTransferData::PixAutomaticoPush {
                    account_number,
                    branch_code,
                    bank_identifier,
                } => (account_number, branch_code, bank_identifier),
                _ => {
                    return Err(errors::ConnectorError::MissingRequiredField {
                        field_name: "payment_method_data.bank_transfer.pix_automatico_push".into(),
                    })?
                }
            },
            _ => {
                return Err(errors::ConnectorError::MissingRequiredField {
                    field_name: "payment_method_data.bank_transfer.pix_automatico_push".into(),
                })?
            }
        };

        // Extract customer document details
        let customer_document_details = item.customer_document_details.clone().ok_or(
            errors::ConnectorError::MissingRequiredField {
                field_name: "customer.document_details".into(),
            },
        )?;

        let (cpf, cnpj) = match customer_document_details.document_type {
            common_types::customers::DocumentKind::Cpf => {
                (Some(customer_document_details.document_number), None)
            }
            common_types::customers::DocumentKind::Cnpj => {
                (None, Some(customer_document_details.document_number))
            }
            common_types::customers::DocumentKind::Psn
            | common_types::customers::DocumentKind::Other => {
                (Some(customer_document_details.document_number), None)
            }
        };

        Ok(Self {
            id_rec: item
                .request
                .get_connector_mandate_id()
                .ok_or(errors::ConnectorError::MissingConnectorMandateID)?
                .into(),
            calendario: SantanderPixAutomaticCalendarRequest {
                data_expiracao_solicitacao,
            },
            destinatario: SantanderPixAutomaticDestinationRequest {
                agencia: bank_transfer_data
                    .1
                    .clone()
                    .ok_or(errors::ConnectorError::MissingRequiredField {
                        field_name: "payment_method_data.bank_transfer.branch_code".into(),
                    })?
                    .expose()
                    .into(),
                conta: bank_transfer_data
                    .0
                    .clone()
                    .ok_or(errors::ConnectorError::MissingRequiredField {
                        field_name: "payment_method_data.bank_transfer.account_number".into(),
                    })?
                    .expose()
                    .into(),
                cpf,
                cnpj,
                ispb_participante: bank_transfer_data
                    .2
                    .clone()
                    .ok_or(errors::ConnectorError::MissingRequiredField {
                        field_name: "payment_method_data.bank_transfer.bank_identifier".into(),
                    })?
                    .expose()
                    .into(),
            },
        })
    }
}

fn get_wait_screen_metadata(
    expiry_in_secs: u64,
) -> CustomResult<Option<Value>, errors::ConnectorError> {
    let current_time = common_utils::date_time::now()
        .assume_utc()
        .unix_timestamp_nanos();
    let expiry_duration_nanos = i128::from(expiry_in_secs) * 1_000_000_000;
    // confirm this value from sdk team
    let delay_in_secs: u16 = 5;
    let frequency: u16 = u16::try_from(expiry_in_secs / u64::from(delay_in_secs))
        .change_context(errors::ConnectorError::ParsingFailed)
        .attach_printable("Failed to convert frequency to u16")?;

    Ok(Some(serde_json::json!(WaitScreenData {
        display_from_timestamp: current_time,
        display_to_timestamp: Some(current_time + expiry_duration_nanos),
        poll_config: Some(PollConfig {
            delay_in_secs,
            frequency,
        }),
    })))
}

impl From<AccountType> for SantanderAccountType {
    fn from(account_type: AccountType) -> Self {
        match account_type {
            AccountType::Current => Self::Corrente,
            AccountType::Savings => Self::Poupanca,
            AccountType::Payment => Self::Pagamento,
        }
    }
}

impl From<SantanderMandatePeriodicity> for Periodicidade {
    fn from(item: SantanderMandatePeriodicity) -> Self {
        match item {
            SantanderMandatePeriodicity::Weekly => Self::Semanal,
            SantanderMandatePeriodicity::Monthly => Self::Mensal,
            SantanderMandatePeriodicity::Quarterly => Self::Trimestral,
            SantanderMandatePeriodicity::Semiannually => Self::Semestral,
            SantanderMandatePeriodicity::Annually => Self::Anual,
        }
    }
}

pub fn decide_access_token_key_suffix(
    current_flow_info: Option<CurrentFlowInfo>,
    payment_method_type: Option<enums::PaymentMethodType>,
    is_mit: bool,
) -> Option<AccessTokenUrlPath> {
    match is_mit {
        true => Some(AccessTokenUrlPath::Leg2),
        false => {
            match (current_flow_info, payment_method_type) {
                (Some(CurrentFlowInfo::Psync { .. }), Some(enums::PaymentMethodType::PixQr)) => {
                    Some(AccessTokenUrlPath::Leg1)
                }
                // Authorize flow
                (
                    Some(CurrentFlowInfo::Authorize { .. }),
                    Some(enums::PaymentMethodType::Boleto),
                ) => Some(AccessTokenUrlPath::Boleto),
                (
                    Some(CurrentFlowInfo::Authorize { .. }),
                    Some(enums::PaymentMethodType::PixQr),
                ) => Some(AccessTokenUrlPath::Leg1),
                (
                    Some(CurrentFlowInfo::Authorize { .. }),
                    Some(enums::PaymentMethodType::PixAutomaticoPush),
                ) => {
                    // redundant case
                    Some(AccessTokenUrlPath::Leg2)
                }
                (
                    Some(CurrentFlowInfo::Authorize { .. }),
                    Some(enums::PaymentMethodType::PixAutomaticoQr),
                ) => Some(AccessTokenUrlPath::Leg1),
                // CompleteAuthorize flow
                (
                    Some(CurrentFlowInfo::CompleteAuthorize { .. }),
                    Some(enums::PaymentMethodType::Boleto),
                ) => Some(AccessTokenUrlPath::Boleto),
                (
                    Some(CurrentFlowInfo::CompleteAuthorize { .. }),
                    Some(enums::PaymentMethodType::PixQr),
                ) => Some(AccessTokenUrlPath::Leg1),
                (
                    Some(CurrentFlowInfo::CompleteAuthorize { .. }),
                    Some(enums::PaymentMethodType::PixAutomaticoPush),
                ) => {
                    // redundant case
                    Some(AccessTokenUrlPath::Leg2)
                }
                (
                    Some(CurrentFlowInfo::CompleteAuthorize { .. }),
                    Some(enums::PaymentMethodType::PixAutomaticoQr),
                ) => {
                    // redundant case
                    Some(AccessTokenUrlPath::Leg2)
                }
                // SetupMandate flow
                (
                    Some(CurrentFlowInfo::SetupMandate { .. }),
                    Some(enums::PaymentMethodType::Boleto),
                ) => Some(AccessTokenUrlPath::Boleto),
                (
                    Some(CurrentFlowInfo::SetupMandate { .. }),
                    Some(enums::PaymentMethodType::PixQr),
                ) => Some(AccessTokenUrlPath::Leg1),
                (
                    Some(CurrentFlowInfo::SetupMandate { .. }),
                    Some(enums::PaymentMethodType::PixAutomaticoPush),
                ) => Some(AccessTokenUrlPath::Leg2),
                (
                    Some(CurrentFlowInfo::SetupMandate { .. }),
                    Some(enums::PaymentMethodType::PixAutomaticoQr),
                ) => Some(AccessTokenUrlPath::Leg2),
                // UpdatePostConfirm flow
                (
                    Some(CurrentFlowInfo::UpdatePostConfirm { .. }),
                    Some(enums::PaymentMethodType::Boleto),
                ) => Some(AccessTokenUrlPath::Boleto),
                (
                    Some(CurrentFlowInfo::UpdatePostConfirm { .. }),
                    Some(enums::PaymentMethodType::PixQr),
                ) => Some(AccessTokenUrlPath::Leg1),
                (
                    Some(CurrentFlowInfo::UpdatePostConfirm { .. }),
                    Some(enums::PaymentMethodType::PixAutomaticoPush),
                ) => Some(AccessTokenUrlPath::Leg2),
                (
                    Some(CurrentFlowInfo::UpdatePostConfirm { .. }),
                    Some(enums::PaymentMethodType::PixAutomaticoQr),
                ) => None,

                (None, Some(enums::PaymentMethodType::Boleto)) => Some(AccessTokenUrlPath::Boleto),
                (None, Some(enums::PaymentMethodType::PixQr)) => Some(AccessTokenUrlPath::Leg1),
                (
                    Some(CurrentFlowInfo::Psync { .. }),
                    Some(enums::PaymentMethodType::PixAutomaticoPush),
                ) => Some(AccessTokenUrlPath::Leg2),
                (
                    Some(CurrentFlowInfo::Psync { request_data }),
                    Some(enums::PaymentMethodType::PixAutomaticoQr),
                ) => {
                    let expiry_type = get_qr_code_type(request_data.connector_meta);
                    match expiry_type {
                        Some(ExpiryType::Immediate) | Some(ExpiryType::Scheduled) => {
                            Some(AccessTokenUrlPath::Leg1)
                        }
                        None => Some(AccessTokenUrlPath::Leg2),
                    }
                }
                (_, Some(enums::PaymentMethodType::Boleto)) => Some(AccessTokenUrlPath::Boleto),
                (
                    Some(CurrentFlowInfo::Execute),
                    Some(
                        enums::PaymentMethodType::PixAutomaticoPush
                        | enums::PaymentMethodType::PixAutomaticoQr
                        | enums::PaymentMethodType::PixQr,
                    ),
                ) => Some(AccessTokenUrlPath::Leg1),
                (None, Some(enums::PaymentMethodType::PixAutomaticoPush)) => {
                    Some(AccessTokenUrlPath::Leg2)
                }
                (None, Some(enums::PaymentMethodType::PixAutomaticoQr)) => {
                    Some(AccessTokenUrlPath::Leg2)
                }
                (
                    Some(CurrentFlowInfo::ConnectorWebhookRegister { request_data }),
                    Some(enums::PaymentMethodType::PixAutomaticoQr),
                ) => {
                    let base_url = request_data.base_url.to_string();
                    if base_url.contains("{chaveKey}") || base_url.contains("%7BchaveKey%7D") {
                        Some(AccessTokenUrlPath::Leg1)
                    } else {
                        Some(AccessTokenUrlPath::Leg2)
                    }
                }
                (
                    Some(CurrentFlowInfo::ConnectorWebhookRegister { .. }),
                    Some(enums::PaymentMethodType::PixAutomaticoPush),
                ) => Some(AccessTokenUrlPath::Leg2),
                (
                    Some(CurrentFlowInfo::ConnectorWebhookRegister { .. }),
                    Some(enums::PaymentMethodType::PixQr),
                ) => Some(AccessTokenUrlPath::Leg1),
                // No payment method type or unsupported payment method type
                (_, None) => None,
                (_, Some(_)) => None,
            }
        }
    }
}

impl From<SantanderJourneyType> for Option<ExpiryType> {
    fn from(item: SantanderJourneyType) -> Self {
        match item {
            SantanderJourneyType::Jornada3 => Some(ExpiryType::Immediate),
            SantanderJourneyType::Jornada4 => Some(ExpiryType::Scheduled),
            _ => None,
        }
    }
}

impl TryFrom<&ConnectorWebhookRegisterRouterData> for SantanderWebhookRegisterRequest {
    type Error = Error;
    fn try_from(item: &ConnectorWebhookRegisterRouterData) -> Result<Self, Self::Error> {
        Ok(Self {
            webhook_url: Secret::new(item.request.webhook_url.clone().expose().to_string()),
        })
    }
}

impl TryFrom<&ConnectorWebhookRegisterRouterData> for SantanderBoletoWebhookRegisterRequest {
    type Error = Error;
    fn try_from(item: &ConnectorWebhookRegisterRouterData) -> Result<Self, Self::Error> {
        let santander_mca_metadata = SantanderMetadataObject::try_from(&item.connector_meta_data)?;
        let boleto_metadata = santander_mca_metadata
            .boleto
            .ok_or(errors::ConnectorError::NoConnectorMetaData)?;

        Ok(Self {
            workspace_type: "BILLING".to_string(),
            description: "Workspace de Cobrança".to_string(),
            covenants: vec![
                crate::connectors::santander::requests::SantanderBoletoCovenant {
                    code: boleto_metadata.covenant_code.peek().clone(),
                },
            ],
            webhook_url: Secret::new(item.request.webhook_url.clone().expose()),
            bank_slip_billing_webhook_active: true,
            pix_billing_webhook_active: true,
        })
    }
}

fn santander_composite_webhook_id(
    payment_method_type: Option<enums::PaymentMethodType>,
    connector_webhook_id: &str,
) -> String {
    let pmt_slug = payment_method_type
        .map(|pmt| format!("{:?}", pmt).to_lowercase())
        .unwrap_or_else(|| "unknown".to_string());
    format!("santander_{}_{}", pmt_slug, connector_webhook_id)
}

impl
    TryFrom<
        ResponseRouterData<
            ConnectorWebhookRegister,
            SantanderPixWebhookRegisterResponse,
            ConnectorWebhookRegisterRequest,
            ConnectorWebhookRegisterResponse,
        >,
    > for ConnectorWebhookRegisterRouterData
{
    type Error = Error;
    fn try_from(
        item: ResponseRouterData<
            ConnectorWebhookRegister,
            SantanderPixWebhookRegisterResponse,
            ConnectorWebhookRegisterRequest,
            ConnectorWebhookRegisterResponse,
        >,
    ) -> Result<Self, Self::Error> {
        Ok(ConnectorWebhookRegisterRouterData {
            response: Ok(ConnectorWebhookRegisterResponse {
                identifier: item.data.request.scope.clone(),
                connector_webhook_id: Some(santander_composite_webhook_id(
                    item.data.payment_method_type,
                    &item.response.chave,
                )),
                status: common_enums::WebhookRegistrationStatus::Success,
                error_code: None,
                error_message: None,
                metadata: None,
            }),
            ..item.data
        })
    }
}

impl
    TryFrom<
        ResponseRouterData<
            ConnectorWebhookRegister,
            SantanderBoletoWebhookRegisterResponse,
            ConnectorWebhookRegisterRequest,
            ConnectorWebhookRegisterResponse,
        >,
    > for ConnectorWebhookRegisterRouterData
{
    type Error = Error;
    fn try_from(
        item: ResponseRouterData<
            ConnectorWebhookRegister,
            SantanderBoletoWebhookRegisterResponse,
            ConnectorWebhookRegisterRequest,
            ConnectorWebhookRegisterResponse,
        >,
    ) -> Result<Self, Self::Error> {
        let workspace_id = item.response.id.clone();
        let metadata = Some(
            serde_json::to_value(SantanderMetadataPatch {
                boleto: BoletoMetadataPatch {
                    workspace_id: Secret::new(workspace_id),
                },
            })
            .change_context(errors::ConnectorError::ParsingFailed)
            .map(common_utils::pii::SecretSerdeValue::new)?,
        );

        Ok(ConnectorWebhookRegisterRouterData {
            response: Ok(ConnectorWebhookRegisterResponse {
                identifier: item.data.request.scope.clone(),
                connector_webhook_id: Some(santander_composite_webhook_id(
                    item.data.payment_method_type,
                    &item.response.id,
                )),
                status: common_enums::WebhookRegistrationStatus::Success,
                error_code: None,
                error_message: None,
                metadata,
            }),
            ..item.data
        })
    }
}

impl
    TryFrom<
        ResponseRouterData<
            ConnectorWebhookRegister,
            SantanderEmptyResponse,
            ConnectorWebhookRegisterRequest,
            ConnectorWebhookRegisterResponse,
        >,
    > for ConnectorWebhookRegisterRouterData
{
    type Error = Error;
    fn try_from(
        item: ResponseRouterData<
            ConnectorWebhookRegister,
            SantanderEmptyResponse,
            ConnectorWebhookRegisterRequest,
            ConnectorWebhookRegisterResponse,
        >,
    ) -> Result<Self, Self::Error> {
        Ok(ConnectorWebhookRegisterRouterData {
            response: Ok(ConnectorWebhookRegisterResponse {
                identifier: item.data.request.scope.clone(),
                connector_webhook_id: Some(santander_composite_webhook_id(
                    item.data.payment_method_type,
                    &common_utils::generate_uuid_v4().to_string(),
                )),
                status: common_enums::WebhookRegistrationStatus::Success,
                error_code: None,
                error_message: None,
                metadata: None,
            }),
            ..item.data
        })
    }
}

pub fn is_dummy_webhook(id_rec: &str) -> bool {
    id_rec.to_uppercase().contains("TESTE")
}

fn get_pix_automatico_rec_webhook_connector_metadata(
    rec_data: &SantanderPixAutomaticoRecWebhookBody,
) -> Result<Option<Value>, Error> {
    let connector_metadata = rec_data
        .recs
        .first()
        .filter(|entry| {
            matches!(entry.status, RecurrenceStatus::Aprovada)
                && matches!(
                    get_pix_automatico_journey_type(entry),
                    Some(SantanderJourneyType::Jornada1 | SantanderJourneyType::Jornada2)
                )
        })
        .and_then(|entry| {
            entry
                .atualizacao
                .as_ref()
                .and_then(|updates| {
                    updates
                        .iter()
                        .find(|update| matches!(update.status, Some(RecurrenceStatus::Aprovada)))
                })
                .map(|update| (entry, update))
        })
        .map(|(entry, update)| {
            let data = SantanderData {
                end_to_end_id: None,
                journey_name: get_pix_automatico_journey_name(entry),
                paid_at: Some(update.data),
            };
            serde_json::to_value(data).change_context(errors::ConnectorError::ParsingFailed)
        })
        .transpose()?;

    Ok(connector_metadata)
}

fn get_pix_automatico_journey_name(
    entry: &SantanderPixAutomaticoRecWebhookEntry,
) -> Option<SantanderJourneyName> {
    get_pix_automatico_journey_type(entry).map(SantanderJourneyName::from)
}

impl From<&SantanderJourneyType> for SantanderJourneyName {
    fn from(journey_type: &SantanderJourneyType) -> Self {
        match journey_type {
            SantanderJourneyType::Jornada1 => Self::Journey1,
            SantanderJourneyType::Jornada2 => Self::Journey2,
            SantanderJourneyType::Jornada3 => Self::Journey3,
            SantanderJourneyType::Jornada4 => Self::Journey4,
            SantanderJourneyType::AguardandoDefinicao => Self::AwaitingDefinition,
        }
    }
}

pub fn get_pix_automatico_journey_type(
    entry: &SantanderPixAutomaticoRecWebhookEntry,
) -> Option<&SantanderJourneyType> {
    entry
        .ativacao
        .as_ref()
        .and_then(|activation| activation.tipo_jornada.as_ref())
}

impl TryFrom<&MandateRevokeRouterData> for SantanderCancelRecurrenceRequest {
    type Error = error_stack::Report<errors::ConnectorError>;

    fn try_from(_value: &MandateRevokeRouterData) -> Result<Self, Self::Error> {
        Ok(Self {
            status: SantanderCancelRecurrenceStatus::Cancelada,
        })
    }
}

impl
    TryFrom<
        ResponseRouterData<
            MandateRevoke,
            SantanderPixAutomaticRecResponse,
            MandateRevokeRequestData,
            MandateRevokeResponseData,
        >,
    > for MandateRevokeRouterData
{
    type Error = error_stack::Report<errors::ConnectorError>;

    fn try_from(
        item: ResponseRouterData<
            MandateRevoke,
            SantanderPixAutomaticRecResponse,
            MandateRevokeRequestData,
            MandateRevokeResponseData,
        >,
    ) -> Result<Self, Self::Error> {
        match item.response.status {
            RecurrenceStatus::Cancelada => Ok(Self {
                response: Ok(MandateRevokeResponseData {
                    mandate_status: common_enums::MandateStatus::Revoked,
                }),
                ..item.data
            }),
            status => Err(
                errors::ConnectorError::UnexpectedResponseError(bytes::Bytes::from(format!(
                    "recurrence was not cancelled at Santander, status: {status:?}"
                )))
                .into(),
            ),
        }
    }
}
