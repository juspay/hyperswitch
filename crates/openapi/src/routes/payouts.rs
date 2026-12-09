/// Payouts - Create
#[utoipa::path(
    post,
    path = "/payouts/create",
    request_body(
        content = PayoutsCreateRequest,
        examples(
            (
                "Normal payout" = (
                    value = json!({"amount": 1000, "currency": "USD"})
                )
            ),
            (
                "External vault proxy payout (not yet implemented)" = (
                    value = json!({
                        "payout_id": "payout_proxy_merchant_1001",
                        "merchant_order_reference_id": "merchant_payout_1001",
                        "amount": 1000,
                        "currency": "USD",
                        "customer_id": "cus_external_vault_123",
                        "payout_method_id": "pm_external_vault_123",
                        "profile_id": "pro_external_vault_123",
                        "confirm": true,
                        "auto_fulfill": true,
                        "payout_type": "card",
                        "recurring": false,
                        "entity_type": "Individual",
                        "connector": ["cybersource"]
                    })
                )
            )
        )
    ),
    responses(
        (status = 200, description = "Payout created", body = PayoutCreateResponse),
        (status = 400, description = "Missing mandatory fields or invalid request"),
        (status = 404, description = "Customer does not exist in the merchant's records"),
        (status = 501, description = "External-vault proxy payout execution is not implemented yet")
    ),
    tag = "Payouts",
    operation_id = "Create a Payout",
    security(("api_key" = []))
)]
pub async fn payouts_create() {}

/// Payouts - Retrieve
#[utoipa::path(
    get,
    path = "/payouts/{payout_id}",
    params(
        ("payout_id" = String, Path, description = "The identifier for payout"),
        ("force_sync" = Option<bool>, Query, description = "Sync with the connector to get the payout details (defaults to false)")
    ),
    responses(
        (status = 200, description = "Payout retrieved", body = PayoutCreateResponse),
        (status = 404, description = "Payout does not exist in our records")
    ),
    tag = "Payouts",
    operation_id = "Retrieve a Payout",
    security(("api_key" = []))
)]
pub async fn payouts_retrieve() {}

/// Payouts - Update
///
/// Updates payout details while preserving the amount, currency, and associated customer. Supplied customer contact details are ignored. Do not include amount, currency, customer_id, or customer.id.
#[utoipa::path(
    post,
    path = "/payouts/{payout_id}",
    params(
        ("payout_id" = String, Path, description = "The identifier for payout")
    ),
    request_body=PayoutUpdateRequest,
    responses(
        (status = 200, description = "Payout updated", body = PayoutCreateResponse),
        (status = 400, description = "Missing mandatory fields or invalid request"),
        (status = 404, description = "Payout or its customer does not exist in the merchant's records"),
        (status = 422, description = "Request contains fields that cannot be updated")
    ),
    tag = "Payouts",
    operation_id = "Update a Payout",
    security(("api_key" = []))
)]
pub async fn payouts_update() {}

/// Payouts - Cancel
#[utoipa::path(
    post,
    path = "/payouts/{payout_id}/cancel",
    params(
        ("payout_id" = String, Path, description = "The identifier for payout")
    ),
    request_body=PayoutCancelRequest,
    responses(
        (status = 200, description = "Payout cancelled", body = PayoutCreateResponse),
        (status = 400, description = "Missing Mandatory fields")
    ),
    tag = "Payouts",
    operation_id = "Cancel a Payout",
    security(("api_key" = []))
)]
pub async fn payouts_cancel() {}

/// Payouts - Fulfill
///
/// Fulfills the existing payout using the payout_id from the URL. Request body fields are ignored.
#[utoipa::path(
    post,
    path = "/payouts/{payout_id}/fulfill",
    params(
        ("payout_id" = String, Path, description = "The identifier for payout")
    ),
    responses(
        (status = 200, description = "Payout fulfilled", body = PayoutCreateResponse),
        (status = 400, description = "Missing Mandatory fields"),
        (status = 404, description = "Payout or its customer does not exist in the merchant's records")
    ),
    tag = "Payouts",
    operation_id = "Fulfill a Payout",
    security(("api_key" = []))
)]
pub async fn payouts_fulfill() {}

/// Payouts - Accept
///
/// Accept a payout in `requires_review` status and fulfill it using the payout fulfillment flow.
/// Payouts in any other status cannot be accepted.
///
/// Review actions require the shared Superposition flag `should_allow_review_flow`, which defaults to `false`, to be explicitly enabled by a matching organization, merchant, or profile override.
#[utoipa::path(
    post,
    path = "/payouts/{payout_id}/accept",
    params(
        ("payout_id" = String, Path, description = "The identifier for payout")
    ),
    responses(
        (status = 200, description = "Payout accepted and fulfilled", body = PayoutCreateResponse),
        (status = 400, description = "Missing mandatory fields or payout review flow is not enabled for this profile"),
        (status = 404, description = "Payout or its customer does not exist in the merchant's records"),
        (status = 422, description = "Payout is not in requires_review status")
    ),
    tag = "Payouts",
    operation_id = "Accept a Payout",
    security(("api_key" = []))
)]
pub async fn payouts_accept() {}

/// Payouts - Reject
///
/// Reject a payout in `requires_review` status and cancel it using the payout cancellation flow.
/// Payouts in any other status cannot be rejected.
///
/// Review actions require the shared Superposition flag `should_allow_review_flow`, which defaults to `false`, to be explicitly enabled by a matching organization, merchant, or profile override.
#[utoipa::path(
    post,
    path = "/payouts/{payout_id}/reject",
    params(
        ("payout_id" = String, Path, description = "The identifier for payout")
    ),
    responses(
        (status = 200, description = "Payout rejected and cancelled", body = PayoutCreateResponse),
        (status = 400, description = "Missing mandatory fields or payout review flow is not enabled for this profile"),
        (status = 404, description = "Payout does not exist in the merchant's records"),
        (status = 422, description = "Payout is not in requires_review status")
    ),
    tag = "Payouts",
    operation_id = "Reject a Payout",
    security(("api_key" = []))
)]
pub async fn payouts_reject() {}

/// Payouts - List
#[utoipa::path(
    get,
    path = "/payouts/list",
    params(
        ("customer_id" = String, Query, description = "The identifier for customer"),
        ("starting_after" = String, Query, description = "A cursor for use in pagination, fetch the next list after some object"),
        ("ending_before" = String, Query, description = "A cursor for use in pagination, fetch the previous list before some object"),
        ("limit" = String, Query, description = "limit on the number of objects to return"),
        ("created" = String, Query, description = "The time at which payout is created"),
        ("time_range" = String, Query, description = "The time range for which objects are needed. TimeRange has two fields start_time and end_time from which objects can be filtered as per required scenarios (created_at, time less than, greater than etc).")
    ),
    responses(
        (status = 200, description = "Payouts listed", body = PayoutListResponse),
        (status = 404, description = "Payout not found")
    ),
    tag = "Payouts",
    operation_id = "List payouts using generic constraints",
    security(("api_key" = []))
)]
pub async fn payouts_list() {}

/// Payouts - List for the Given Profiles
#[utoipa::path(
    get,
    path = "/payouts/profile/list",
    params(
        ("customer_id" = String, Query, description = "The identifier for customer"),
        ("starting_after" = String, Query, description = "A cursor for use in pagination, fetch the next list after some object"),
        ("ending_before" = String, Query, description = "A cursor for use in pagination, fetch the previous list before some object"),
        ("limit" = String, Query, description = "limit on the number of objects to return"),
        ("created" = String, Query, description = "The time at which payout is created"),
        ("time_range" = String, Query, description = "The time range for which objects are needed. TimeRange has two fields start_time and end_time from which objects can be filtered as per required scenarios (created_at, time less than, greater than etc).")
    ),
    responses(
        (status = 200, description = "Payouts listed", body = PayoutListResponse),
        (status = 404, description = "Payout not found")
    ),
    tag = "Payouts",
    operation_id = "List payouts using generic constraints for the given Profiles",
    security(("api_key" = []))
)]
pub async fn payouts_list_profile() {}

/// Payouts - List available filters
#[utoipa::path(
    post,
    path = "/payouts/filter",
    request_body=TimeRange,
    responses(
        (status = 200, description = "Filters listed", body = PayoutListFilters)
    ),
    tag = "Payouts",
    operation_id = "List available payout filters",
    security(("api_key" = []))
)]
pub async fn payouts_list_filters() {}

/// Payouts - List using filters
#[utoipa::path(
    post,
    path = "/payouts/list",
    request_body=PayoutListFilterConstraints,
    responses(
        (status = 200, description = "Payouts filtered", body = PayoutListResponse),
        (status = 404, description = "Payout not found")
    ),
    tag = "Payouts",
    operation_id = "Filter payouts using specific constraints",
    security(("api_key" = []))
)]
pub async fn payouts_list_by_filter() {}

/// Payouts - List using filters for the given Profiles
#[utoipa::path(
    post,
    path = "/payouts/list",
    request_body=PayoutListFilterConstraints,
    responses(
        (status = 200, description = "Payouts filtered", body = PayoutListResponse),
        (status = 404, description = "Payout not found")
    ),
    tag = "Payouts",
    operation_id = "Filter payouts using specific constraints for the given Profiles",
    security(("api_key" = []))
)]
pub async fn payouts_list_by_filter_profile() {}

/// Payouts - Confirm
///
/// Confirms the existing payout while preserving the amount, currency, and associated customer. Supplied customer contact details are ignored. Do not include amount, currency, customer_id, or customer.id.
#[utoipa::path(
    post,
    path = "/payouts/{payout_id}/confirm",
    params(
        ("payout_id" = String, Path, description = "The identifier for payout")
    ),
    request_body=PayoutConfirmRequest,
    responses(
        (status = 200, description = "Payout updated", body = PayoutCreateResponse),
        (status = 400, description = "Missing mandatory fields or invalid request"),
        (status = 404, description = "Payout or its customer does not exist in the merchant's records"),
        (status = 422, description = "Request contains fields that cannot be updated")
    ),
    tag = "Payouts",
    operation_id = "Confirm a Payout",
    security(("api_key" = []))
)]
pub async fn payouts_confirm() {}
