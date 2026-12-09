//! Form dispatch, key handling and per-row CSV parsing. The legacy path must stay unchanged.
use actix_web::{
    http::header, test as actix_test, web, App, HttpRequest, HttpResponse, ResponseError,
};

use super::*;

const CARD_NUMBER: &str = "4242424242424242";
const CUSTOMER_KEY: &str = "synthetic_customer_secret";

// The route reads the key from this header and passes it on; the form has no key field.
async fn inspect(
    request: HttpRequest,
    form::MultipartForm(form): form::MultipartForm<PaymentMethodsMigrateForm>,
) -> HttpResponse {
    let key = request
        .headers()
        .get("X-Customer-Api-Key")
        .and_then(|value| value.to_str().ok())
        .map(|value| hyperswitch_masking::StrongSecret::new(value.to_string()));
    match form.validate_and_get_payment_method_records(key) {
        Ok((_, batch, mca_ids)) => HttpResponse::Ok().json(serde_json::json!({
            "debug": format!("{batch:?}"),
            "logged": hyperswitch_masking::masked_serialize(&batch).expect("serializable"),
            "modular": matches!(batch, MigrationBatch::Modular(_)),
            "mca_ids": mca_ids,
        })),
        Err(error) => HttpResponse::build(error.status_code()).body(error.to_string()),
    }
}

struct Request<'a> {
    fields: Vec<(&'a str, &'a str)>,
    header_key: Option<&'a str>,
    csv: String,
}

impl Default for Request<'_> {
    fn default() -> Self {
        Self {
            fields: vec![("merchant_connector_ids", "mca_test")],
            header_key: None,
            csv: format!(
                "customer_id,raw_card_number,billing_address_city\ncus_1,{CARD_NUMBER},Austin\n"
            ),
        }
    }
}

async fn send(request: Request<'_>) -> (u16, String) {
    let app = actix_test::init_service(App::new().route("/", web::post().to(inspect))).await;
    let mut body = String::new();
    for (name, value) in [("merchant_id", "merchant_test")]
        .into_iter()
        .chain(request.fields)
    {
        body.push_str(&format!(
            "--boundary\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n"
        ));
    }
    body.push_str(&format!("--boundary\r\nContent-Disposition: form-data; name=\"file\"; filename=\"cards.csv\"\r\nContent-Type: text/csv\r\n\r\n{}\r\n--boundary--\r\n", request.csv));
    let mut builder = actix_test::TestRequest::post().uri("/").insert_header((
        header::CONTENT_TYPE,
        "multipart/form-data; boundary=boundary",
    ));
    if let Some(key) = request.header_key {
        builder = builder.insert_header(("X-Customer-Api-Key", key));
    }
    let response = actix_test::call_service(&app, builder.set_payload(body).to_request()).await;
    let status = response.status().as_u16();
    let body = actix_test::read_body(response).await;
    (status, String::from_utf8(body.to_vec()).expect("UTF8"))
}

fn modular_fields<'a>() -> Vec<(&'a str, &'a str)> {
    vec![
        ("merchant_connector_ids", "mca_test"),
        ("use_modular_customer_creation", "true"),
    ]
}

#[actix_web::test]
async fn requests_without_the_flag_stay_legacy_and_log_the_same_records() {
    for (flag, header_key, form_key) in [
        (None, None, None),
        (Some("false"), None, None),
        (None, Some(CUSTOMER_KEY), None),
        (Some("false"), Some(CUSTOMER_KEY), Some(CUSTOMER_KEY)),
    ] {
        let mut request = Request {
            header_key,
            ..Default::default()
        };
        request
            .fields
            .extend(flag.map(|flag| ("use_modular_customer_creation", flag)));
        request
            .fields
            .extend(form_key.map(|key| ("customer_api_key", key)));
        let (status, body) = send(request).await;
        assert_eq!(status, 200, "{body}");
        let body: serde_json::Value = serde_json::from_str(&body).expect("JSON");
        assert_eq!(body.pointer("/modular"), Some(&serde_json::json!(false)));
        assert_eq!(
            body.pointer("/mca_ids"),
            Some(&serde_json::json!(["mca_test"]))
        );
        // The logged payload is still the plain list of masked records.
        assert_eq!(
            body.pointer("/logged/0/customer_id"),
            Some(&serde_json::json!("cus_1"))
        );
        assert_eq!(
            body.pointer("/logged/0/line_number"),
            Some(&serde_json::json!(1))
        );
        assert!(!body.to_string().contains(CARD_NUMBER));
        assert!(!body.to_string().contains(CUSTOMER_KEY));
    }
}

#[actix_web::test]
async fn legacy_errors_and_row_count_are_unchanged() {
    // One unreadable legacy row still fails the whole request, with the parser message.
    let (status, body) = send(Request {
        csv: "customer_id,original_transaction_amount\ncus_1,abc\n".to_string(),
        ..Default::default()
    })
    .await;
    assert_eq!(status, 400);
    assert!(body.contains("CSV deserialize error"), "{body}");

    let (status, body) = send(Request {
        csv: "customer_id,merchant_connector_id\ncus_1,mca_row\n".to_string(),
        ..Default::default()
    })
    .await;
    assert_eq!(status, 422);
    assert!(
        body.contains("Record at line 1 has merchant_connector_id"),
        "{body}"
    );

    for (fields, message) in [
        (
            vec![
                ("merchant_connector_id", "mca_1"),
                ("merchant_connector_ids", "mca_2"),
            ],
            "Both merchant_connector_id and merchant_connector_ids cannot be provided",
        ),
        (
            vec![],
            "Either merchant_connector_id or merchant_connector_ids must be provided",
        ),
    ] {
        let (status, body) = send(Request {
            fields,
            ..Default::default()
        })
        .await;
        assert_eq!(status, 422);
        assert!(body.contains(message), "{body}");
    }

    // Unknown columns are ignored and the modular row limit does not apply.
    let rows = (0..=MAX_MODULAR_MIGRATION_ROWS).map(|row| format!("cus_{row},x\n"));
    let (status, body) = send(Request {
        csv: format!("customer_id,unknown\n{}", rows.collect::<String>()),
        ..Default::default()
    })
    .await;
    assert_eq!(status, 200);
    let body: serde_json::Value = serde_json::from_str(&body).expect("JSON");
    assert_eq!(
        body.pointer("/logged")
            .and_then(|rows| rows.as_array())
            .map(Vec::len),
        Some(MAX_MODULAR_MIGRATION_ROWS + 1)
    );
}

#[actix_web::test]
async fn modular_key_comes_from_the_header_and_is_never_logged() {
    let (status, body) = send(Request {
        fields: modular_fields(),
        header_key: Some(CUSTOMER_KEY),
        ..Default::default()
    })
    .await;
    assert_eq!(status, 200, "{body}");
    let parsed: serde_json::Value = serde_json::from_str(&body).expect("JSON");
    assert_eq!(parsed.pointer("/modular"), Some(&serde_json::json!(true)));
    // Nothing of a modular batch reaches the logs: no key, card, city or customer reference.
    assert_eq!(parsed.pointer("/logged"), Some(&serde_json::json!({})));
    for value in [CUSTOMER_KEY, CARD_NUMBER, "Austin", "cus_1"] {
        assert!(!body.contains(value), "leaked {value}: {body}");
    }
}

#[actix_web::test]
async fn missing_or_empty_key_and_invalid_flag_are_rejected() {
    for header_key in [None, Some(""), Some("   ")] {
        let (status, body) = send(Request {
            fields: modular_fields(),
            header_key,
            ..Default::default()
        })
        .await;
        assert_eq!(status, 422);
        assert!(body.contains("X-Customer-Api-Key"), "{body}");
    }
    // The old form field is ignored, so it cannot replace the header.
    let mut fields = modular_fields();
    fields.push(("customer_api_key", CUSTOMER_KEY));
    let (status, body) = send(Request {
        fields,
        ..Default::default()
    })
    .await;
    assert_eq!(status, 422);
    assert!(!body.contains(CUSTOMER_KEY));

    let (status, _) = send(Request {
        fields: vec![
            ("merchant_connector_ids", "mca_test"),
            ("use_modular_customer_creation", "invalid"),
        ],
        header_key: Some(CUSTOMER_KEY),
        ..Default::default()
    })
    .await;
    assert_eq!(status, 400);
}

fn batch(csv: &str) -> ModularMigrationBatch {
    ModularMigrationBatch {
        csv: csv.as_bytes().to_vec().into(),
        conflicting_column: "merchant_connector_id",
        customer_api_key: CUSTOMER_KEY.to_string().into(),
    }
}

#[test]
fn unknown_duplicate_and_missing_columns_fail_the_request() {
    assert!(
        batch("customer_id,raw_card_number\ncus_1,4242424242424242\n")
            .parse_rows()
            .is_ok()
    );
    for csv in [
        "",
        "customer_id,card_cvc\ncus_1,123\n",
        "customer_id,customer_id\ncus_1,cus_1\n",
        "raw_card_number\n4242424242424242\n",
    ] {
        let error = batch(csv)
            .parse_rows()
            .expect_err("bad headers")
            .to_string();
        assert!(error.contains("migration_csv_headers_invalid"), "{error}");
        assert!(!error.contains("card_cvc"), "{error}");
    }
}

#[test]
fn a_bad_row_is_reported_with_its_columns_and_keeps_its_valid_ones() {
    let rows = batch(concat!(
        "customer_id,email,billing_address_country,original_transaction_amount,merchant_connector_id,billing_address_city\n",
        "cus_good,a@example.com,US,5,,Austin\n",
        "cus_bad,not-an-email,ZZ,abc,,Austin\n",
        "cus_short,a@example.com\n",
        "cus_conflict,a@example.com,US,,mca_row,Austin\n",
        "cus_last,,,,,\"two\nlines\"\n",
    ))
    .parse_rows()
    .expect("headers are valid");
    let summary = rows
        .iter()
        .map(|row| {
            (
                row.line_number,
                row.record
                    .as_ref()
                    .map(|record| record.customer_id.get_string_repr()),
                row.invalid_columns.clone(),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        summary,
        vec![
            (1, Some("cus_good"), Some(vec![])),
            (
                2,
                Some("cus_bad"),
                Some(vec![
                    "email".to_string(),
                    "billing_address_country".to_string(),
                    "original_transaction_amount".to_string()
                ])
            ),
            (3, None, None),
            (
                4,
                Some("cus_conflict"),
                Some(vec!["merchant_connector_id".to_string()])
            ),
            (5, Some("cus_last"), Some(vec![])),
        ]
    );
}

#[test]
fn an_unusable_customer_id_is_reported_as_a_column() {
    let long_id = "x".repeat(200);
    let rows = batch(&format!("customer_id,name\n{long_id},Customer Name\n"))
        .parse_rows()
        .expect("headers are valid");
    let row = rows.first().expect("row");
    assert!(row.record.is_none());
    assert_eq!(row.invalid_columns, Some(vec!["customer_id".to_string()]));
}

#[test]
fn five_hundred_rows_are_accepted_and_one_more_is_rejected() {
    let csv = |rows: usize| {
        let rows = (0..rows).map(|row| format!("cus_{row}\n"));
        format!("customer_id\n{}", rows.collect::<String>())
    };
    assert_eq!(MAX_MODULAR_MIGRATION_ROWS, 500);
    let rows = batch(&csv(500)).parse_rows().expect("at the limit");
    assert_eq!(rows.len(), 500);
    assert_eq!(rows.last().map(|row| row.line_number), Some(500));
    for count in [501, 5_000] {
        let error = batch(&csv(count))
            .parse_rows()
            .expect_err("above the limit");
        assert!(error.to_string().contains("migration_csv_rows_exceeded"));
    }
}
