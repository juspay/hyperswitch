#[cfg(feature = "payouts")]
use common_enums::PayoutStatus;
use hyperswitch_domain_models::router_response_types::SurchargeCalculationResponseData;

use super::{payments_grpc, ErrorResponse, PayoutsResponseData};
use crate::types::transformers::ForeignTryFrom;

fn connector_error() -> payments_grpc::ErrorInfo {
    payments_grpc::ErrorInfo {
        connector_details: Some(payments_grpc::ConnectorErrorDetails {
            code: Some("connector_error".to_string()),
            message: Some("connector rejected the request".to_string()),
            reason: Some("invalid request".to_string()),
            ..Default::default()
        }),
        ..Default::default()
    }
}

#[cfg(feature = "payouts")]
#[test]
fn payout_connector_http_error_maps_to_error_response() {
    let response = payments_grpc::PayoutServiceTransferResponse {
        payout_status: Some(payments_grpc::payout_enums::PayoutStatus::Failed.into()),
        connector_payout_id: Some("connector-payout-id".to_string()),
        error: Some(connector_error()),
        status_code: 422,
        ..Default::default()
    };

    let result =
        <Result<PayoutsResponseData, ErrorResponse> as ForeignTryFrom<_>>::foreign_try_from((
            response,
            PayoutStatus::Pending,
        ))
        .expect("the UCS payout response should be parseable");
    let error = result.expect_err("connector HTTP errors must use RouterData's error path");

    assert_eq!(error.status_code, 422);
    assert_eq!(error.code, "connector_error");
    assert_eq!(
        error.connector_transaction_id.as_deref(),
        Some("connector-payout-id")
    );
}

#[cfg(feature = "payouts")]
#[test]
fn payout_http_success_preserves_business_failure_status() {
    let response = payments_grpc::PayoutServiceTransferResponse {
        payout_status: Some(payments_grpc::payout_enums::PayoutStatus::Failed.into()),
        connector_payout_id: Some("connector-payout-id".to_string()),
        error: Some(connector_error()),
        status_code: 200,
        ..Default::default()
    };

    let result =
        <Result<PayoutsResponseData, ErrorResponse> as ForeignTryFrom<_>>::foreign_try_from((
            response,
            PayoutStatus::Pending,
        ))
        .expect("the UCS payout response should be parseable");
    let response = result.expect("HTTP-success business failures retain payout status");

    assert_eq!(response.status, Some(PayoutStatus::Failed));
    assert_eq!(response.error_code.as_deref(), Some("connector_error"));
}

#[cfg(feature = "payouts")]
#[test]
fn payout_purpose_maps_all_router_values_and_preserves_absence() {
    use common_enums::PayoutPurpose as RouterPurpose;
    use payments_grpc::payout_enums::PayoutPurpose as UcsPurpose;

    let mappings = [
        (RouterPurpose::FamilySupport, UcsPurpose::FamilySupport, 1),
        (RouterPurpose::Expatriation, UcsPurpose::Expatriation, 2),
        (
            RouterPurpose::TravelAndTourism,
            UcsPurpose::TravelAndTourism,
            3,
        ),
        (RouterPurpose::Education, UcsPurpose::Education, 4),
        (
            RouterPurpose::MedicalTreatment,
            UcsPurpose::MedicalTreatment,
            5,
        ),
        (RouterPurpose::EmergencyNeed, UcsPurpose::EmergencyNeed, 6),
        (RouterPurpose::Leisure, UcsPurpose::Leisure, 7),
        (RouterPurpose::Savings, UcsPurpose::Savings, 8),
        (RouterPurpose::Gifts, UcsPurpose::Gifts, 9),
        (RouterPurpose::Donations, UcsPurpose::Donations, 10),
        (
            RouterPurpose::FinancialServices,
            UcsPurpose::FinancialServices,
            11,
        ),
        (RouterPurpose::ItServices, UcsPurpose::ItServices, 12),
        (RouterPurpose::Investment, UcsPurpose::Investment, 13),
        (RouterPurpose::Insurance, UcsPurpose::Insurance, 14),
        (RouterPurpose::LoanPayment, UcsPurpose::LoanPayment, 15),
        (RouterPurpose::Pension, UcsPurpose::Pension, 16),
        (RouterPurpose::Royalties, UcsPurpose::Royalties, 17),
        (RouterPurpose::Other, UcsPurpose::Other, 18),
        (RouterPurpose::Income, UcsPurpose::Income, 19),
    ];

    for (router_purpose, ucs_purpose, wire_value) in mappings {
        let mapped = super::payout_purpose_to_ucs(Some(router_purpose));
        assert_eq!(mapped, Some(i32::from(ucs_purpose)));
        assert_eq!(mapped, Some(wire_value));
    }
    assert_eq!(i32::from(UcsPurpose::Unspecified), 0);
    assert_eq!(super::payout_purpose_to_ucs(None), None);
}

#[test]
fn surcharge_connector_error_is_not_defaulted_to_zero() {
    let response = payments_grpc::SurchargeServiceCalculateResponse {
        connector_surcharge_id: Some("connector-surcharge-id".to_string()),
        status_code: 502,
        error: Some(connector_error()),
        ..Default::default()
    };

    let result = <Result<SurchargeCalculationResponseData, ErrorResponse> as ForeignTryFrom<
            _,
        >>::foreign_try_from(response)
        .expect("the UCS surcharge response should be parseable");
    let error = result.expect_err("connector errors must not become a zero surcharge");

    assert_eq!(error.status_code, 502);
    assert_eq!(error.code, "connector_error");
}

fn header_payload_with_client_platform(
    x_client_platform: Option<common_enums::ClientPlatform>,
) -> hyperswitch_domain_models::payments::HeaderPayload {
    hyperswitch_domain_models::payments::HeaderPayload {
        x_client_platform,
        ..Default::default()
    }
}

#[test]
fn client_platform_header_maps_to_grpc_client_platform() {
    let cases = [
        (
            common_enums::ClientPlatform::Web,
            Some(payments_grpc::ClientPlatform::Web),
        ),
        (
            common_enums::ClientPlatform::Ios,
            Some(payments_grpc::ClientPlatform::Ios),
        ),
        (
            common_enums::ClientPlatform::Android,
            Some(payments_grpc::ClientPlatform::Android),
        ),
        (common_enums::ClientPlatform::Unknown, None),
    ];

    for (header_value, expected) in cases {
        let header_payload = header_payload_with_client_platform(Some(header_value.clone()));
        assert_eq!(
            super::get_grpc_client_platform(Some(&header_payload)),
            expected.map(i32::from),
            "header value {header_value:?}"
        );
    }
}

#[test]
fn missing_client_platform_header_leaves_grpc_client_platform_unset() {
    let header_payload = header_payload_with_client_platform(None);
    assert_eq!(super::get_grpc_client_platform(Some(&header_payload)), None);
    assert_eq!(super::get_grpc_client_platform(None), None);
}

#[cfg(feature = "payouts")]
#[test]
fn tes_beneficiary_maps_to_prism_without_losing_leading_zeros() {
    use api_models::payouts::{BankTransfer, PayoutMethodData, TesBankTransfer};
    use common_enums::BankType;
    use hyperswitch_masking::{PeekInterface, Secret};
    let method = PayoutMethodData::BankTransfer(BankTransfer::Tes(TesBankTransfer {
        bank_account_number: Secret::new("0012345678".to_string()),
        bank_code: Some("001".to_string()),
        bank_account_type: Some(BankType::Salary),
        account_holder_name: Some(Secret::new("Maria Gonzalez".to_string())),
        tax_id: Some(Secret::new("123456785".to_string())),
    }));
    let PayoutMethodData::BankTransfer(bank) = &method else {
        panic!("bank transfer expected")
    };
    let source =
        payments_grpc::SourceBankData::foreign_try_from(bank).expect("Prism source bank data");
    let Some(payments_grpc::source_bank_data::SourceBankData::Tes(source_tes)) =
        source.source_bank_data
    else {
        panic!("TES source bank protobuf variant expected")
    };
    let result =
        payments_grpc::PayoutMethod::foreign_try_from(&method).expect("Prism payout method");
    let Some(payments_grpc::payout_method::PayoutMethodData::Tes(tes)) = result.payout_method_data
    else {
        panic!("TES protobuf variant expected")
    };
    assert_eq!(
        tes.bank_account_number.as_ref().expect("account").peek(),
        "0012345678"
    );
    assert_eq!(
        serde_json::to_value(&source_tes).expect("source TES"),
        serde_json::to_value(&tes).expect("beneficiary TES")
    );
    assert_eq!(tes.bank_code.as_deref(), Some("001"));
    assert_eq!(
        tes.bank_account_type,
        Some(payments_grpc::BankType::Salary.into())
    );
    assert_eq!(tes.tax_id.as_ref().expect("document").peek(), "123456785");
    assert_eq!(
        tes.account_holder_name
            .as_ref()
            .expect("beneficiary")
            .peek(),
        "Maria Gonzalez"
    );
}

#[cfg(feature = "payouts")]
#[test]
fn explicit_pending_submission_errors_remain_pending_until_get() {
    use crate::types::UcsPayoutTransferResponseData;
    for http_code in [200, 400, 409, 412, 500] {
        let response = payments_grpc::PayoutServiceTransferResponse {
            payout_status: Some(payments_grpc::payout_enums::PayoutStatus::Pending.into()),
            connector_payout_id: Some("12345".to_string()),
            error: Some(connector_error()),
            status_code: http_code,
            ..Default::default()
        };
        let result = UcsPayoutTransferResponseData::foreign_try_from((
            response,
            PayoutStatus::RequiresFulfillment,
        ))
        .expect("response conversion");
        assert_eq!(u32::from(result.status_code), http_code);
        let payout = result
            .router_data_response
            .expect("preserve explicit pending outcome");
        assert_eq!(payout.status, Some(PayoutStatus::Pending));
        assert_eq!(payout.connector_payout_id.as_deref(), Some("12345"));
        assert_eq!(payout.error_code.as_deref(), Some("connector_error"));
    }
    for status in [
        payments_grpc::payout_enums::PayoutStatus::Unspecified,
        payments_grpc::payout_enums::PayoutStatus::Failed,
    ] {
        let response = payments_grpc::PayoutServiceTransferResponse {
            payout_status: Some(status.into()),
            error: Some(connector_error()),
            status_code: 400,
            ..Default::default()
        };
        assert!(
            UcsPayoutTransferResponseData::foreign_try_from((response, PayoutStatus::Pending))
                .expect("response conversion")
                .router_data_response
                .is_err()
        );
    }
}
