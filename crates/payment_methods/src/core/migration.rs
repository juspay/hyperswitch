use std::collections;

use actix_multipart::form::{self, bytes, text};
use api_models::payment_methods as pm_api;
use common_utils::{events, fp_utils, id_type};
use csv::Reader;
use error_stack::ResultExt;
#[cfg(feature = "v1")]
use hyperswitch_domain_models::{api, platform};
use hyperswitch_masking::PeekInterface;
use rdkafka::message::ToBytes;
use router_env::instrument;

use crate::core::errors;
#[cfg(feature = "v1")]
use crate::{controller as pm, state};
pub mod payment_methods;
pub use payment_methods::migrate_payment_method;

#[cfg(feature = "v1")]
type PmMigrationResult<T> =
    errors::CustomResult<api::ApplicationResponse<T>, errors::ApiErrorResponse>;

#[cfg(feature = "v1")]
pub async fn migrate_payment_methods(
    state: &state::PaymentMethodsState,
    payment_methods: Vec<pm_api::PaymentMethodRecord>,
    merchant_id: &id_type::MerchantId,
    platform: &platform::Platform,
    mca_ids: Option<Vec<id_type::MerchantConnectorAccountId>>,
    controller: &dyn pm::PaymentMethodsController,
) -> PmMigrationResult<Vec<pm_api::PaymentMethodMigrationResponse>> {
    let mut result = Vec::with_capacity(payment_methods.len());

    for record in payment_methods {
        let req = pm_api::PaymentMethodMigrate::try_from((
            &record,
            merchant_id.clone(),
            mca_ids.as_ref(),
        ))
        .map_err(|err| errors::ApiErrorResponse::InvalidRequestData {
            message: format!("error: {err:?}"),
        })
        .attach_printable("record deserialization failed");

        let res = match req {
            Ok(migrate_request) => {
                let res = migrate_payment_method(
                    state,
                    migrate_request,
                    merchant_id,
                    platform,
                    controller,
                )
                .await;
                match res {
                    Ok(api::ApplicationResponse::Json(response)) => Ok(response),
                    Err(e) => Err(e.to_string()),
                    _ => Err("Failed to migrate payment method".to_string()),
                }
            }
            Err(e) => Err(e.to_string()),
        };

        result.push(pm_api::PaymentMethodMigrationResponse::from((res, record)));
    }
    Ok(api::ApplicationResponse::Json(result))
}

#[derive(Debug, form::MultipartForm)]
pub struct PaymentMethodsMigrateForm {
    #[multipart(limit = "1MB")]
    pub file: bytes::Bytes,

    pub merchant_id: text::Text<id_type::MerchantId>,

    pub merchant_connector_id: Option<text::Text<id_type::MerchantConnectorAccountId>>,

    pub merchant_connector_ids: Option<text::Text<String>>,

    /// Omitted/false selects the existing migration handler and response contract.
    pub use_modular_customer_creation: Option<text::Text<bool>>,
}

pub const MAX_MODULAR_MIGRATION_ROWS: usize = 500;

/// Records of a migration request. Legacy records are parsed up front; modular rows are parsed
/// after authentication, so that a bad row fails alone.
#[derive(Debug, serde::Serialize)]
#[serde(untagged)]
pub enum MigrationBatch {
    Legacy(Vec<pm_api::PaymentMethodRecord>),
    Modular(ModularMigrationBatch),
}

impl events::ApiEventMetric for MigrationBatch {
    fn get_api_event_type(&self) -> Option<events::ApiEventsType> {
        Some(events::ApiEventsType::Miscellaneous)
    }
}

/// Holds raw cards and a merchant key, so nothing in it is logged or serialized.
#[derive(Debug, serde::Serialize)]
pub struct ModularMigrationBatch {
    #[serde(skip)]
    csv: hyperswitch_masking::StrongSecret<Vec<u8>>,
    /// MCA column that a row must leave empty, because the form used the other variant.
    #[serde(skip)]
    conflicting_column: &'static str,
    /// Temporary merchant credential for customer calls; the batch itself uses admin auth.
    #[serde(skip)]
    pub customer_api_key: hyperswitch_masking::StrongSecret<String>,
}

#[derive(Debug)]
pub struct ModularMigrationRow {
    pub line_number: i64,
    /// Built from the valid columns; absent when the row has no usable `customer_id`.
    pub record: Option<pm_api::PaymentMethodRecord>,
    /// `None` when the row does not have the same number of columns as the header.
    pub invalid_columns: Option<Vec<String>>,
}

impl ModularMigrationBatch {
    /// Bad headers or too many rows fail the request; an unreadable row is returned as invalid.
    pub fn parse_rows(&self) -> Result<Vec<ModularMigrationRow>, errors::ApiErrorResponse> {
        let invalid_headers = || errors::ApiErrorResponse::InvalidRequestData {
            message: "migration_csv_headers_invalid: unknown, duplicate or missing columns"
                .to_string(),
        };
        // Derive the allow-list from the existing record, without modifying legacy CSV parsing.
        let allowed = serde_json::from_value::<pm_api::PaymentMethodRecord>(serde_json::json!({
            "customer_id": "migration_header_check"
        }))
        .and_then(serde_json::to_value)
        .map_err(|_| invalid_headers())?;
        let mut reader = Reader::from_reader(self.csv.peek().as_slice());
        let headers = reader.headers().map_err(|_| invalid_headers())?.clone();
        let unique = headers.iter().collect::<collections::HashSet<_>>();
        fp_utils::when(
            unique.len() != headers.len()
                || !unique.contains("customer_id")
                || unique.iter().any(|header| allowed.get(header).is_none()),
            || Err(invalid_headers()),
        )?;
        let rows = reader
            .records()
            // One extra row is enough to know that the limit is exceeded.
            .take(MAX_MODULAR_MIGRATION_ROWS + 1)
            .zip(1..)
            .map(|(values, line_number)| self.parse_row(line_number, &headers, values.ok()))
            .collect::<Vec<_>>();
        fp_utils::when(rows.len() > MAX_MODULAR_MIGRATION_ROWS, || {
            Err(errors::ApiErrorResponse::InvalidRequestData {
                message: format!(
                    "migration_csv_rows_exceeded: at most {MAX_MODULAR_MIGRATION_ROWS} rows are allowed"
                ),
            })
        })?;
        Ok(rows)
    }

    // Check every column on its own: CSV errors can echo values and stop at the first bad column.
    fn parse_row(
        &self,
        line_number: i64,
        headers: &csv::StringRecord,
        values: Option<csv::StringRecord>,
    ) -> ModularMigrationRow {
        let (valid, invalid): (Vec<_>, Vec<_>) = values
            .iter()
            .flat_map(|values| headers.iter().zip(values.iter()))
            .partition(|(header, value)| self.is_valid_column(header, value));
        let (valid_headers, valid_values): (csv::StringRecord, csv::StringRecord) =
            valid.into_iter().unzip();
        ModularMigrationRow {
            line_number,
            record: valid_values.deserialize(Some(&valid_headers)).ok(),
            invalid_columns: values.as_ref().map(|_| {
                invalid
                    .into_iter()
                    .map(|(header, _)| header.to_string())
                    .collect()
            }),
        }
    }

    fn is_valid_column(&self, header: &str, value: &str) -> bool {
        let (headers, values) = match header {
            "customer_id" => (vec![header], vec![value]),
            _ => (
                vec!["customer_id", header],
                vec!["migration_column_check", value],
            ),
        };
        (header != self.conflicting_column || value.is_empty())
            && csv::StringRecord::from(values)
                .deserialize::<pm_api::PaymentMethodRecord>(Some(&csv::StringRecord::from(headers)))
                .is_ok()
    }
}

#[cfg(all(test, feature = "v1"))]
mod customer_options_tests {
    // Verify optional-field dispatch, secret handling and the unchanged legacy default.
    use actix_web::{http::header, test, web, App, HttpResponse};

    use super::*;

    #[actix_web::test]
    async fn unknown_and_duplicate_modular_columns_are_rejected() {
        assert!(validate_modular_csv_headers(
            b"customer_id,raw_card_number\ncus_one,4242424242424242\n"
        )
        .is_ok());
        assert!(validate_modular_csv_headers(b"customer_id,card_cvc\ncus_one,123\n").is_err());
        assert!(
            validate_modular_csv_headers(b"customer_id,customer_id\ncus_one,cus_one\n").is_err()
        );
    }

    async fn inspect(
        form::MultipartForm(mut form): form::MultipartForm<PaymentMethodsMigrateForm>,
    ) -> HttpResponse {
        match form.take_customer_migration_options() {
            Ok(CustomerMigrationOptions::Legacy) => HttpResponse::Ok().body("legacy"),
            Ok(options @ CustomerMigrationOptions::Modular { .. }) => {
                HttpResponse::Ok().body(format!("{options:?}"))
            }
            Err(_) => HttpResponse::BadRequest().finish(),
        }
    }

    fn multipart(flag: Option<&str>, key: Option<&str>) -> String {
        let mut body = String::new();
        for (name, value) in [
            ("merchant_id", Some("merchant_test")),
            ("merchant_connector_ids", Some("mca_test")),
            ("use_modular_customer_creation", flag),
            ("customer_api_key", key),
        ] {
            if let Some(value) = value {
                body.push_str(&format!("--test-boundary\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n"));
            }
        }
        body.push_str("--test-boundary\r\nContent-Disposition: form-data; name=\"file\"; filename=\"cards.csv\"\r\nContent-Type: text/csv\r\n\r\ncustomer_id\ncustomer_one\n\r\n--test-boundary--\r\n");
        body
    }

    #[actix_web::test]
    async fn multipart_dispatch_preserves_legacy_and_masks_modular_key() {
        let app = test::init_service(App::new().route("/", web::post().to(inspect))).await;
        for (flag, key) in [
            (None, None),
            (Some("false"), None),
            (None, Some("unused_secret")),
            (Some("false"), Some("unused_secret")),
        ] {
            let request = test::TestRequest::post()
                .uri("/")
                .insert_header((
                    header::CONTENT_TYPE,
                    "multipart/form-data; boundary=test-boundary",
                ))
                .set_payload(multipart(flag, key))
                .to_request();
            let response = test::call_service(&app, request).await;
            assert!(response.status().is_success());
            assert_eq!(test::read_body(response).await, "legacy");
        }
        let request = test::TestRequest::post()
            .uri("/")
            .insert_header((
                header::CONTENT_TYPE,
                "multipart/form-data; boundary=test-boundary",
            ))
            .set_payload(multipart(Some("true"), Some("synthetic_customer_secret")))
            .to_request();
        let response = test::call_service(&app, request).await;
        assert!(response.status().is_success());
        let body = test::read_body(response).await;
        let text = std::str::from_utf8(&body).expect("UTF8");
        assert!(text.contains("Modular"));
        assert!(!text.contains("synthetic_customer_secret"));
    }

    #[actix_web::test]
    async fn modular_key_is_required_and_invalid_flag_is_rejected() {
        let app = test::init_service(App::new().route("/", web::post().to(inspect))).await;
        for (flag, key) in [
            ("true", None),
            ("true", Some("  ")),
            ("invalid", Some("synthetic_customer_secret")),
        ] {
            let request = test::TestRequest::post()
                .uri("/")
                .insert_header((
                    header::CONTENT_TYPE,
                    "multipart/form-data; boundary=test-boundary",
                ))
                .set_payload(multipart(Some(flag), key))
                .to_request();
            assert_eq!(
                test::call_service(&app, request).await.status(),
                actix_web::http::StatusCode::BAD_REQUEST
            );
        }
    }
}

pub struct MerchantConnectorValidator;

impl MerchantConnectorValidator {
    pub fn parse_comma_separated_ids(
        ids_string: &str,
    ) -> Result<Vec<id_type::MerchantConnectorAccountId>, errors::ApiErrorResponse> {
        // Estimate capacity based on comma count
        let capacity = ids_string.matches(',').count() + 1;
        let mut result = Vec::with_capacity(capacity);

        for id in ids_string.split(',') {
            let trimmed_id = id.trim();
            if !trimmed_id.is_empty() {
                let mca_id = id_type::MerchantConnectorAccountId::wrap(trimmed_id.to_string())
                    .map_err(|_| errors::ApiErrorResponse::InvalidRequestData {
                        message: format!("Invalid merchant_connector_account_id: {trimmed_id}"),
                    })?;
                result.push(mca_id);
            }
        }

        Ok(result)
    }

    fn validate_form_csv_conflicts(
        records: &[pm_api::PaymentMethodRecord],
        form_has_single_id: bool,
        form_has_multiple_ids: bool,
    ) -> Result<(), errors::ApiErrorResponse> {
        if form_has_single_id {
            // If form has merchant_connector_id, CSV records should not have merchant_connector_ids
            for (index, record) in records.iter().enumerate() {
                if record.merchant_connector_ids.is_some() {
                    return Err(errors::ApiErrorResponse::InvalidRequestData {
                        message: format!(
                            "Record at line {} has merchant_connector_ids but form has merchant_connector_id. Only one should be provided",
                            index + 1
                        ),
                    });
                }
            }
        }

        if form_has_multiple_ids {
            // If form has merchant_connector_ids, CSV records should not have merchant_connector_id
            for (index, record) in records.iter().enumerate() {
                if record.merchant_connector_id.is_some() {
                    return Err(errors::ApiErrorResponse::InvalidRequestData {
                        message: format!(
                            "Record at line {} has merchant_connector_id but form has merchant_connector_ids. Only one should be provided",
                            index + 1
                        ),
                    });
                }
            }
        }

        Ok(())
    }
}

type MigrationValidationResult = Result<
    (
        id_type::MerchantId,
        MigrationBatch,
        Option<Vec<id_type::MerchantConnectorAccountId>>,
    ),
    errors::ApiErrorResponse,
>;

impl PaymentMethodsMigrateForm {
    pub fn validate_and_get_payment_method_records(
        self,
        customer_api_key: Option<hyperswitch_masking::StrongSecret<String>>,
    ) -> MigrationValidationResult {
        // Step 1: Validate form-level conflicts
        let form_has_single_id = self.merchant_connector_id.is_some();
        let form_has_multiple_ids = self.merchant_connector_ids.is_some();

        if form_has_single_id && form_has_multiple_ids {
            return Err(errors::ApiErrorResponse::InvalidRequestData {
                message: "Both merchant_connector_id and merchant_connector_ids cannot be provided"
                    .to_string(),
            });
        }

        // Ensure at least one is provided
        if !form_has_single_id && !form_has_multiple_ids {
            return Err(errors::ApiErrorResponse::InvalidRequestData {
                message: "Either merchant_connector_id or merchant_connector_ids must be provided"
                    .to_string(),
            });
        }

        let batch = if self
            .use_modular_customer_creation
            .as_ref()
            .is_some_and(|value| **value)
        {
            MigrationBatch::Modular(ModularMigrationBatch {
                csv: self.file.data.to_vec().into(),
                conflicting_column: if form_has_single_id {
                    "merchant_connector_ids"
                } else {
                    "merchant_connector_id"
                },
                customer_api_key: customer_api_key
                    .filter(|key| !key.peek().trim().is_empty())
                    .ok_or_else(|| errors::ApiErrorResponse::InvalidRequestData {
                        message:
                            "X-Customer-Api-Key header is required for modular customer migration"
                                .to_string(),
                    })?,
            })
        } else {
            // Step 2: Parse CSV
            let records = parse_csv(self.file.data.to_bytes()).map_err(|e| {
                errors::ApiErrorResponse::PreconditionFailed {
                    message: e.to_string(),
                }
            })?;

            // Step 3: Validate CSV vs Form conflicts
            MerchantConnectorValidator::validate_form_csv_conflicts(
                &records,
                form_has_single_id,
                form_has_multiple_ids,
            )?;
            MigrationBatch::Legacy(records)
        };

        // Step 4: Prepare the merchant connector account IDs for return
        let mca_ids = if let Some(ref single_id) = self.merchant_connector_id {
            Some(vec![(**single_id).clone()])
        } else if let Some(ref ids_string) = self.merchant_connector_ids {
            let parsed_ids = MerchantConnectorValidator::parse_comma_separated_ids(ids_string)?;
            if parsed_ids.is_empty() {
                None
            } else {
                Some(parsed_ids)
            }
        } else {
            None
        };

        // Step 5: Return the updated structure
        Ok((self.merchant_id.clone(), batch, mca_ids))
    }
}

fn parse_csv(data: &[u8]) -> csv::Result<Vec<pm_api::PaymentMethodRecord>> {
    let mut csv_reader = Reader::from_reader(data);
    let mut records = Vec::new();
    let mut id_counter = 0;
    for result in csv_reader.deserialize() {
        let mut record: pm_api::PaymentMethodRecord = result?;
        id_counter += 1;
        record.line_number = Some(id_counter);
        records.push(record);
    }
    Ok(records)
}

#[instrument(skip_all)]
pub fn validate_card_expiry(
    card_exp_month: &hyperswitch_masking::Secret<String>,
    card_exp_year: &hyperswitch_masking::Secret<String>,
) -> errors::CustomResult<(), errors::ApiErrorResponse> {
    let exp_month = card_exp_month
        .peek()
        .to_string()
        .parse::<u8>()
        .change_context(errors::ApiErrorResponse::InvalidDataValue {
            field_name: "card_exp_month".into(),
        })?;
    ::cards::CardExpirationMonth::try_from(exp_month).change_context(
        errors::ApiErrorResponse::PreconditionFailed {
            message: "Invalid Expiry Month".to_string(),
        },
    )?;

    let year_str = card_exp_year.peek().to_string();

    validate_card_exp_year(year_str).change_context(
        errors::ApiErrorResponse::PreconditionFailed {
            message: "Invalid Expiry Year".to_string(),
        },
    )?;

    Ok(())
}

fn validate_card_exp_year(year: String) -> Result<(), errors::ValidationError> {
    let year_str = year.to_string();
    if year_str.len() == 2 || year_str.len() == 4 {
        year_str
            .parse::<u16>()
            .map_err(|_| errors::ValidationError::InvalidValue {
                message: "card_exp_year".to_string(),
            })?;
        Ok(())
    } else {
        Err(errors::ValidationError::InvalidValue {
            message: "invalid card expiration year".to_string(),
        })
    }
}

#[derive(Debug)]
pub struct RecordMigrationStatus {
    pub card_migrated: Option<bool>,
    pub payment_method_migrated: Option<bool>,
    pub network_token_migrated: Option<bool>,
    pub connector_mandate_details_migrated: Option<bool>,
    pub network_transaction_migrated: Option<bool>,
}

#[derive(Debug)]
pub struct RecordMigrationStatusBuilder {
    pub card_migrated: Option<bool>,
    pub payment_method_migrated: Option<bool>,
    pub network_token_migrated: Option<bool>,
    pub connector_mandate_details_migrated: Option<bool>,
    pub network_transaction_migrated: Option<bool>,
}

impl RecordMigrationStatusBuilder {
    pub fn new() -> Self {
        Self {
            card_migrated: None,
            payment_method_migrated: None,
            network_token_migrated: None,
            connector_mandate_details_migrated: None,
            network_transaction_migrated: None,
        }
    }

    pub fn card_migrated(&mut self, card_migrated: bool) {
        self.card_migrated = Some(card_migrated);
    }

    pub fn payment_method_migrated(&mut self, payment_method_migrated: bool) {
        self.payment_method_migrated = Some(payment_method_migrated);
    }

    pub fn network_token_migrated(&mut self, network_token_migrated: Option<bool>) {
        self.network_token_migrated = network_token_migrated;
    }

    pub fn connector_mandate_details_migrated(
        &mut self,
        connector_mandate_details_migrated: Option<bool>,
    ) {
        self.connector_mandate_details_migrated = connector_mandate_details_migrated;
    }

    pub fn network_transaction_id_migrated(&mut self, network_transaction_migrated: Option<bool>) {
        self.network_transaction_migrated = network_transaction_migrated;
    }

    pub fn build(self) -> RecordMigrationStatus {
        RecordMigrationStatus {
            card_migrated: self.card_migrated,
            payment_method_migrated: self.payment_method_migrated,
            network_token_migrated: self.network_token_migrated,
            connector_mandate_details_migrated: self.connector_mandate_details_migrated,
            network_transaction_migrated: self.network_transaction_migrated,
        }
    }
}

impl Default for RecordMigrationStatusBuilder {
    fn default() -> Self {
        Self::new()
    }
}
