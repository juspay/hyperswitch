//! The customer flows must match the modular service contract.
use hyperswitch_interfaces::micro_service::ClientOperation;

use super::*;

fn reference() -> id_type::CustomerId {
    id_type::CustomerId::wrap("45630_user_one".to_string()).expect("reference")
}

fn response(id: &str) -> ModularCustomerResponse {
    serde_json::from_value(serde_json::json!({
        "id": id, "merchant_reference_id": "45630_user_one",
        "name": "Customer Name", "email": "customer@example.com"
    }))
    .expect("response")
}

#[test]
fn create_posts_the_reference_name_and_email() {
    assert_eq!(CreateCustomer::METHOD, request::Method::Post);
    assert_eq!(CreateCustomer::PATH_TEMPLATE, "/{prefix}/customers");
    let request = CreateCustomerV1Request {
        customer: ModularCustomerCreateRequest {
            merchant_reference_id: reference(),
            name: "Customer Name".to_string().into(),
            email: serde_json::from_value(serde_json::json!("customer@example.com"))
                .expect("email"),
        },
        modular_service_prefix: "v2".to_string(),
    };
    assert_eq!(
        CreateCustomer.path_params(&request),
        vec![("prefix", "v2".to_string())]
    );
    let payload = CreateCustomer
        .transform_request(&request)
        .expect("conversion");
    assert_eq!(
        serde_json::to_value(&payload).expect("JSON"),
        serde_json::json!({
            "merchant_reference_id": "45630_user_one",
            "name": "Customer Name", "email": "customer@example.com"
        })
    );
    assert!(!format!("{request:?}").contains("customer@example.com"));
    assert!(CreateCustomer.body(payload).is_some());
}

#[test]
fn list_filters_by_reference() {
    assert_eq!(ListCustomers::METHOD, request::Method::Get);
    assert_eq!(ListCustomers::PATH_TEMPLATE, "/{prefix}/customers/list");
    let request = ListCustomersV1Request {
        merchant_reference_id: reference(),
        limit: 2,
        modular_service_prefix: "v2".to_string(),
    };
    assert_eq!(
        ListCustomers.query_params(&request),
        vec![
            ("customer_id", "45630_user_one".to_string()),
            ("limit", "2".to_string()),
            ("offset", "0".to_string())
        ]
    );
    assert!(ListCustomers.body(ModularListCustomersRequest).is_none());
}

#[test]
fn only_generated_modular_customer_ids_are_accepted() {
    for id in [
        "45630_user_one",
        "cus_legacy_customer",
        "0a_pm_01926c58bc6e77c09e809964e72af8c8",
        "longcell_cus_01926c58bc6e77c09e809964e72af8c8",
        "0a_cus_not_a_uuid",
        "0a_cus_01926c58bc6e77c09e809964e72af8c8_extra",
    ] {
        assert!(
            CreateCustomer.transform_response(response(id)).is_err(),
            "accepted invalid ID {id}"
        );
        assert!(ListCustomers
            .transform_response(vec![response(id)])
            .is_err());
    }
    let generated =
        id_type::GlobalCustomerId::generate(&id_type::CellId::from_string("0a").expect("cell"));
    let customer = CreateCustomer
        .transform_response(response(generated.get_string_repr()))
        .expect("generated ID");
    assert_eq!(customer.id, generated);
}
