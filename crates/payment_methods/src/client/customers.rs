//! Modular customer list and create flows.

use common_utils::{id_type, pii, request};
use hyperswitch_interfaces::micro_service;

use crate::client::{self, migration};

#[derive(Clone, Debug, serde::Serialize)]
pub struct ModularCustomerCreateRequest {
    pub merchant_reference_id: id_type::CustomerId,
    pub name: hyperswitch_masking::Secret<String>,
    pub email: pii::Email,
}

#[derive(Clone, Debug, serde::Deserialize)]
pub struct ModularCustomerResponse {
    pub id: String,
    pub merchant_reference_id: Option<id_type::CustomerId>,
    pub name: Option<hyperswitch_masking::Secret<String>>,
    pub email: Option<pii::Email>,
}

#[derive(Clone, Debug)]
pub struct CustomerResponse {
    pub id: id_type::GlobalCustomerId,
    pub merchant_reference_id: Option<id_type::CustomerId>,
    pub name: Option<hyperswitch_masking::Secret<String>>,
    pub email: Option<pii::Email>,
}

impl TryFrom<ModularCustomerResponse> for CustomerResponse {
    type Error = micro_service::MicroserviceClientError;

    fn try_from(response: ModularCustomerResponse) -> Result<Self, Self::Error> {
        // The shared ID type also accepts legacy IDs; only a generated modular ID is valid here.
        migration::is_modular_id(&response.id, "cus")
            .then(|| Self {
                id: id_type::GlobalCustomerId::new_unchecked(response.id),
                merchant_reference_id: response.merchant_reference_id,
                name: response.name,
                email: response.email,
            })
            .ok_or_else(|| micro_service::MicroserviceClientError {
                operation: std::any::type_name::<Self>().to_string(),
                kind: micro_service::MicroserviceClientErrorKind::ResponseTransform(
                    "Invalid modular customer ID".to_string(),
                ),
            })
    }
}

/// Create customer flow.
#[derive(Debug)]
pub struct CreateCustomer;

#[derive(Debug)]
pub struct CreateCustomerV1Request {
    pub customer: ModularCustomerCreateRequest,
    pub modular_service_prefix: String,
}

impl TryFrom<&CreateCustomerV1Request> for ModularCustomerCreateRequest {
    type Error = micro_service::MicroserviceClientError;

    fn try_from(request: &CreateCustomerV1Request) -> Result<Self, Self::Error> {
        Ok(request.customer.clone())
    }
}

impl CreateCustomer {
    fn build_body(&self, request: ModularCustomerCreateRequest) -> Option<request::RequestContent> {
        Some(request::RequestContent::Json(Box::new(request)))
    }

    fn build_path_params(&self, request: &CreateCustomerV1Request) -> Vec<(&'static str, String)> {
        vec![("prefix", request.modular_service_prefix.clone())]
    }
}

hyperswitch_interfaces::impl_microservice_flow!(
    CreateCustomer,
    method = request::Method::Post,
    path = "/{prefix}/customers",
    v1_request = CreateCustomerV1Request,
    v2_request = ModularCustomerCreateRequest,
    v2_response = ModularCustomerResponse,
    v1_response = CustomerResponse,
    client = client::PaymentMethodClient<'_>,
    body = CreateCustomer::build_body,
    path_params = CreateCustomer::build_path_params
);

/// List customers by merchant reference flow.
#[derive(Debug)]
pub struct ListCustomers;

#[derive(Debug)]
pub struct ListCustomersV1Request {
    pub merchant_reference_id: id_type::CustomerId,
    pub limit: u16,
    pub modular_service_prefix: String,
}

#[derive(Debug)]
pub struct ModularListCustomersRequest;

#[derive(Debug)]
pub struct ListCustomersResponse(pub Vec<CustomerResponse>);

impl TryFrom<&ListCustomersV1Request> for ModularListCustomersRequest {
    type Error = micro_service::MicroserviceClientError;

    fn try_from(_request: &ListCustomersV1Request) -> Result<Self, Self::Error> {
        Ok(Self)
    }
}

impl TryFrom<Vec<ModularCustomerResponse>> for ListCustomersResponse {
    type Error = micro_service::MicroserviceClientError;

    fn try_from(customers: Vec<ModularCustomerResponse>) -> Result<Self, Self::Error> {
        customers
            .into_iter()
            .map(CustomerResponse::try_from)
            .collect::<Result<Vec<_>, _>>()
            .map(Self)
    }
}

impl ListCustomers {
    fn build_path_params(&self, request: &ListCustomersV1Request) -> Vec<(&'static str, String)> {
        vec![("prefix", request.modular_service_prefix.clone())]
    }

    fn build_query_params(&self, request: &ListCustomersV1Request) -> Vec<(&'static str, String)> {
        vec![
            (
                "customer_id",
                request.merchant_reference_id.get_string_repr().to_string(),
            ),
            ("limit", request.limit.to_string()),
            ("offset", "0".to_string()),
        ]
    }
}

hyperswitch_interfaces::impl_microservice_flow!(
    ListCustomers,
    method = request::Method::Get,
    path = "/{prefix}/customers/list",
    v1_request = ListCustomersV1Request,
    v2_request = ModularListCustomersRequest,
    v2_response = Vec<ModularCustomerResponse>,
    v1_response = ListCustomersResponse,
    client = client::PaymentMethodClient<'_>,
    path_params = ListCustomers::build_path_params,
    query_params = ListCustomers::build_query_params
);

#[cfg(test)]
mod tests;
