/// Customers - Create
///
/// Creates a customer object and stores the customer details to be reused for future payments.
/// To list customers, use `GET /customers/list`.
///
/// If the customer already exists, the API returns a `400` error with code `IR_12`: "Customer with the given `customer_id` already exists".
#[utoipa::path(
    post,
    path = "/customers",
    request_body  (
        content = CustomerRequest,
        examples  (( "Create a customer with name and email" =(
        value =json!( {
            "email": "guest@example.com",
            "name": "John Doe"
        })
        )))
    ),
    responses(
        (status = 200, description = "Customer created.", body = CustomerResponse),
        (status = 400, description = "Invalid data, or customer with the given `customer_id` already exists.")

    ),
    tag = "Customers",
    operation_id = "Create a Customer",
    security(("api_key" = []))
)]
#[cfg(feature = "v1")]
#[deprecated]
pub async fn customers_create() {}

/// Customers - Retrieve
///
/// Retrieves a customer's details.
#[utoipa::path(
    get,
    path = "/customers/{customer_id}",
    params (("customer_id" = String, Path, description = "The ID of the customer.")),
    responses(
        (status = 200, description = "Customer retrieved.", body = CustomerResponse),
        (status = 404, description = "Customer does not exist in our records")
    ),
    tag = "Customers",
    operation_id = "Retrieve a Customer",
    security(("api_key" = []))
)]
#[cfg(feature = "v1")]
#[deprecated]
pub async fn customers_retrieve() {}

/// Customers - Update
///
/// Updates a customer's details. Fields you leave out keep their values. `metadata` is replaced, not merged: send every key you want to keep.
///
/// If the customer has been deleted, the API returns a `400` error with code `IR_11`: "Customer has already been redacted".
#[utoipa::path(
    post,
    path = "/customers/{customer_id}",
    request_body (
        content = CustomerUpdateRequest,
        examples  (( "Update name and email of a customer" =(
        value =json!( {
            "email": "guest@example.com",
            "name": "John Doe"
        })
        )))
    ),
    params (("customer_id" = String, Path, description = "The ID of the customer.")),
    responses(
        (status = 200, description = "Customer updated.", body = CustomerResponse),
        (status = 404, description = "Customer does not exist in our records")
    ),
    tag = "Customers",
    operation_id = "Update a Customer",
    security(("api_key" = []))
)]
#[cfg(feature = "v1")]
#[deprecated]
pub async fn customers_update() {}

/// Customers - Delete
///
/// Deletes a customer record. Their saved payment methods are deleted, and their name, email, phone number, address and other personal details are replaced with `Redacted`. The customer stays in your records: Retrieve and List still return it, with the `Redacted` values.
///
/// If the customer has already been deleted, the API returns a `400` error with code `IR_11`: "Customer has already been redacted".
///
/// If the customer has an active mandate, the API returns a `400` error with code `IR_10`: "Customer has active mandate/subsciption".
#[utoipa::path(
    delete,
    path = "/customers/{customer_id}",
    params (("customer_id" = String, Path, description = "The ID of the customer.")),
    responses(
        (status = 200, description = "Customer deleted.", body = CustomerDeleteResponse),
        (status = 400, description = "Customer has active mandate/subsciption"),
        (status = 404, description = "Customer does not exist in our records")
    ),
    tag = "Customers",
    operation_id = "Delete a Customer",
    security(("api_key" = []))
)]
#[cfg(feature = "v1")]
#[deprecated]
pub async fn customers_delete() {}

/// Customers - List
///
/// Lists all the customers for a merchant. Returns 10 customers unless you set `limit`.
#[utoipa::path(
    get,
    path = "/customers/list",
    params (("offset" = Option<u32>, Query, description = "The number of customers to skip."),
    ("limit" = Option<u16>, Query, description = "The most customers to return. Defaults to 10."),
    ("customer_id" = Option<String>, Query, description = "Return only the customer with this ID.")),
    responses(
        (status = 200, description = "Customers retrieved.", body = Vec<CustomerResponse>),
        (status = 400, description = "Invalid data."),
    ),
    tag = "Customers",
    operation_id = "List all Customers for a Merchant",
    security(("api_key" = []))
)]
#[cfg(feature = "v1")]
#[deprecated]
pub async fn customers_list() {}

/// Customers - Create
///
/// Creates a customer object and stores the customer details to be reused for future payments.
///
/// If the customer already exists, the API returns a `400` error with code `IR_12`: "Customer with the given `customer_id` already exists".
///
/// `document_details` is validated, but this API version doesn't save it, so responses return it as `null`.
#[utoipa::path(
    post,
    path = "/v2/customers",
    params (
        (
            "X-Profile-Id" = String, Header,
            description = "The profile ID associated with the customer.",
            example = "pro_abcdefghijklmnop"
        )
    ),
    request_body  (
        content = CustomerRequest,
        examples  (( "Create a customer with name and email" =(
        value =json!( {
            "email": "guest@example.com",
            "name": "John Doe"
        })
        )))
    ),
    responses(
        (status = 200, description = "Customer created.", body = CustomerResponse),
        (status = 400, description = "Invalid data, or customer with the given `customer_id` already exists.")

    ),
    tag = "Customers",
    operation_id = "Create a Customer",
    security(("api_key" = []))
)]
#[cfg(feature = "v2")]
pub async fn customers_create() {}

/// Customers - Create
///
/// Creates a customer object and stores the customer details to be reused for future payments.
///
/// If the customer already exists, the API returns a `400` error with code `IR_12`: "Customer with the given `customer_id` already exists".
///
/// `document_details` is validated, but this API version doesn't save it, so responses return it as `null`.
#[utoipa::path(
    post,
    path = "/v1/customers",
    params (
        (
            "X-Profile-Id" = String, Header,
            description = "The profile ID associated with the customer.",
            example = "pro_abcdefghijklmnop"
        )
    ),
    request_body  (
        content = CustomerRequest,
        examples  (( "Create a customer with name and email" =(
        value =json!( {
            "email": "guest@example.com",
            "name": "John Doe"
        })
        )))
    ),
    responses(
        (status = 200, description = "Customer created.", body = CustomerResponse),
        (status = 400, description = "Invalid data, or customer with the given `customer_id` already exists.")

    ),
    tag = "Customers",
    operation_id = "Create a Customer",
    security(("api_key" = []))
)]
#[cfg(feature = "v2")]
pub async fn customers_create_v1() {}
/// Customers - Retrieve
///
/// Retrieves a customer's details.
#[utoipa::path(
    get,
    path = "/v2/customers/{id}",
    params (
        ("id" = String, Path, description = "The ID of the customer."),
        (
            "X-Profile-Id" = String, Header,
            description = "The profile ID associated with the customer.",
            example = "pro_abcdefghijklmnop"
        )
    ),
    responses(
        (status = 200, description = "Customer retrieved.", body = CustomerResponse),
        (status = 404, description = "Customer does not exist in our records")
    ),
    tag = "Customers",
    operation_id = "Retrieve a Customer",
    security(("api_key" = []))
)]
#[cfg(feature = "v2")]
pub async fn customers_retrieve() {}

/// Customers - Retrieve using Merchant Reference ID
///
/// Retrieves a customer's details using the merchant-supplied reference ID.
#[utoipa::path(
    get,
    path = "/v2/customers/reference/{merchant_reference_id}",
    params (
        (
            "merchant_reference_id" = String,
            Path,
            description = "The merchant-supplied reference ID for the customer."
        ),
        (
            "X-Profile-Id" = String, Header,
            description = "The profile ID associated with the customer.",
            example = "pro_abcdefghijklmnop"
        )
    ),
    responses(
        (status = 200, description = "Customer retrieved.", body = CustomerResponse),
        (status = 404, description = "Customer does not exist in our records")
    ),
    tag = "Customers",
    operation_id = "Retrieve a Customer using Merchant Reference ID",
    security(("api_key" = []))
)]
#[cfg(feature = "v2")]
pub async fn customers_retrieve_by_merchant_reference_id() {}

/// Customers - Retrieve using Merchant Reference ID
///
/// Retrieves a customer's details using the merchant-supplied reference ID.
/// This path is for deployments that expose the separate Customers API at `/v1/customers`.
/// That service uses `Authorization: api-key=<your_api_key>` and `X-Profile-Id: <your_profile_id>`.
/// On a standalone v1 server, use `GET /customers/{customer_id}` with the merchant key in `api-key`.
#[utoipa::path(
    get,
    path = "/v1/customers/reference/{merchant_reference_id}",
    params (
        (
            "merchant_reference_id" = String,
            Path,
            description = "The merchant-supplied reference ID for the customer."
        ),
        (
            "X-Profile-Id" = String, Header,
            description = "The profile ID associated with the customer.",
            example = "pro_abcdefghijklmnop"
        )
    ),
    responses(
        (status = 200, description = "Customer retrieved.", body = CustomerResponse),
        (status = 404, description = "Customer does not exist in our records")
    ),
    tag = "Customers",
    operation_id = "Retrieve a Customer using Merchant Reference ID",
    security(("api_key" = []))
)]
#[cfg(feature = "v1")]
pub async fn customers_retrieve_by_merchant_reference_id() {}

/// Customers - Retrieve
///
/// Retrieves a customer's details.
#[utoipa::path(
    get,
    path = "/v1/customers/{id}",
    params (
        ("id" = String, Path, description = "The ID of the customer."),
        (
            "X-Profile-Id" = String, Header,
            description = "The profile ID associated with the customer.",
            example = "pro_abcdefghijklmnop"
        )
    ),
    responses(
        (status = 200, description = "Customer retrieved.", body = CustomerResponse),
        (status = 404, description = "Customer does not exist in our records")
    ),
    tag = "Customers",
    operation_id = "Retrieve a Customer",
    security(("api_key" = []))
)]
#[cfg(feature = "v2")]
pub async fn customers_retrieve_v1() {}

/// Customers - Update
///
/// Updates a customer's details. Fields you leave out keep their values. `metadata` is replaced, not merged: send every key you want to keep.
///
/// If the customer has been deleted, the API returns a `400` error with code `IR_11`: "Customer has already been redacted".
///
/// This API version doesn't save `document_details`, so responses return it as `null`.
#[utoipa::path(
    put,
    path = "/v2/customers/{id}",
    request_body (
        content = CustomerUpdateRequest,
        examples  (( "Update name and email of a customer" =(
        value =json!( {
            "email": "guest@example.com",
            "name": "John Doe"
        })
        )))
    ),
    params (
        ("id" = String, Path, description = "The ID of the customer."),
        (
            "X-Profile-Id" = String, Header,
            description = "The profile ID associated with the customer.",
            example = "pro_abcdefghijklmnop"
        )
    ),
    responses(
        (status = 200, description = "Customer updated.", body = CustomerResponse),
        (status = 404, description = "Customer does not exist in our records")
    ),
    tag = "Customers",
    operation_id = "Update a Customer",
    security(("api_key" = []))
)]
#[cfg(feature = "v2")]
pub async fn customers_update() {}

/// Customers - Update
///
/// Updates a customer's details. Fields you leave out keep their values. `metadata` is replaced, not merged: send every key you want to keep.
///
/// If the customer has been deleted, the API returns a `400` error with code `IR_11`: "Customer has already been redacted".
///
/// This API version doesn't save `document_details`, so responses return it as `null`.
#[utoipa::path(
    put,
    path = "/v1/customers/{id}",
    request_body (
        content = CustomerUpdateRequest,
        examples  (( "Update name and email of a customer" =(
        value =json!( {
            "email": "guest@example.com",
            "name": "John Doe"
        })
        )))
    ),
    params (
        ("id" = String, Path, description = "The ID of the customer."),
        (
            "X-Profile-Id" = String, Header,
            description = "The profile ID associated with the customer.",
            example = "pro_abcdefghijklmnop"
        )
    ),
    responses(
        (status = 200, description = "Customer updated.", body = CustomerResponse),
        (status = 404, description = "Customer does not exist in our records")
    ),
    tag = "Customers",
    operation_id = "Update a Customer",
    security(("api_key" = []))
)]
#[cfg(feature = "v2")]
pub async fn customers_update_v1() {}

/// Customers - Delete
///
/// Deletes a customer record. Their saved payment methods are deleted, and their name, email, phone number, address and other personal details are replaced with `Redacted`. List still returns the customer, with the `Redacted` values.
///
/// After the delete, Retrieve, Update and a second Delete return a `400` error with code `IR_11`: "Customer has already been redacted".
///
/// If the customer has an active mandate, the API returns a `400` error with code `IR_10`: "Customer has active mandate/subsciption".
#[utoipa::path(
    delete,
    path = "/v2/customers/{id}",
    params (
        ("id" = String, Path, description = "The ID of the customer."),
        (
            "X-Profile-Id" = String, Header,
            description = "The profile ID associated with the customer.",
            example = "pro_abcdefghijklmnop"
        )
    ),
    responses(
        (status = 200, description = "Customer deleted.", body = CustomerDeleteResponse),
        (status = 400, description = "Customer has active mandate/subsciption"),
        (status = 404, description = "Customer does not exist in our records")
    ),
    tag = "Customers",
    operation_id = "Delete a Customer",
    security(("api_key" = []))
)]
#[cfg(feature = "v2")]
pub async fn customers_delete() {}

/// Customers - Delete
///
/// Deletes a customer record. Their saved payment methods are deleted, and their name, email, phone number, address and other personal details are replaced with `Redacted`. List still returns the customer, with the `Redacted` values.
///
/// After the delete, Retrieve, Update and a second Delete return a `400` error with code `IR_11`: "Customer has already been redacted".
///
/// If the customer has an active mandate, the API returns a `400` error with code `IR_10`: "Customer has active mandate/subsciption".
#[utoipa::path(
    delete,
    path = "/v1/customers/{id}",
    params (
        ("id" = String, Path, description = "The ID of the customer."),
        (
            "X-Profile-Id" = String, Header,
            description = "The profile ID associated with the customer.",
            example = "pro_abcdefghijklmnop"
        )
    ),
    responses(
        (status = 200, description = "Customer deleted.", body = CustomerDeleteResponse),
        (status = 400, description = "Customer has active mandate/subsciption"),
        (status = 404, description = "Customer does not exist in our records")
    ),
    tag = "Customers",
    operation_id = "Delete a Customer",
    security(("api_key" = []))
)]
#[cfg(feature = "v2")]
pub async fn customers_delete_v1() {}
/// Customers - List
///
/// Lists all the customers for a merchant. Returns 10 customers unless you set `limit`.
#[utoipa::path(
    get,
    path = "/v2/customers/list",
    params (
        ("offset" = Option<u32>, Query, description = "The number of customers to skip."),
        ("limit" = Option<u16>, Query, description = "The most customers to return. Defaults to 10."),
        ("customer_id" = Option<String>, Query, description = "Return only the customer with this `merchant_reference_id`."),
        (
            "X-Profile-Id" = String, Header,
            description = "The profile ID associated with the customer.",
            example = "pro_abcdefghijklmnop"
        )
    ),
    responses(
        (status = 200, description = "Customers retrieved.", body = Vec<CustomerResponse>),
        (status = 400, description = "Invalid data."),
    ),
    tag = "Customers",
    operation_id = "List all Customers for a Merchant",
    security(("api_key" = []))
)]
#[cfg(feature = "v2")]
pub async fn customers_list() {}

/// Customers - List
///
/// Lists all the customers for a merchant. Returns 10 customers unless you set `limit`.
#[utoipa::path(
    get,
    path = "/v1/customers/list",
    params (
        ("offset" = Option<u32>, Query, description = "The number of customers to skip."),
        ("limit" = Option<u16>, Query, description = "The most customers to return. Defaults to 10."),
        ("customer_id" = Option<String>, Query, description = "Return only the customer with this `merchant_reference_id`."),
        (
            "X-Profile-Id" = String, Header,
            description = "The profile ID associated with the customer.",
            example = "pro_abcdefghijklmnop"
        )
    ),
    responses(
        (status = 200, description = "Customers retrieved.", body = Vec<CustomerResponse>),
        (status = 400, description = "Invalid data."),
    ),
    tag = "Customers",
    operation_id = "List all Customers for a Merchant",
    security(("api_key" = []))
)]
#[cfg(feature = "v2")]
pub async fn customers_list_v1() {}
