/// Merchant Connector - Create
///
/// Creates a new Merchant Connector for the merchant account. The connector could be a payment processor/facilitator/acquirer or a provider of specialized services like Fraud/Accounting etc.
#[cfg(feature = "v1")]
#[utoipa::path(
    post,
    path = "/account/{account_id}/connectors",
    params(
        ("account_id" = String, Path, description = "The unique identifier for the merchant account")
    ),
    request_body(
        content = MerchantConnectorCreate,
        examples(
            (
                "Create a merchant connector account with minimal fields" = (
                    value = json!({
                        "connector_type": "payment_processor",
                        "connector_name": "adyen",
                        "connector_account_details": {
                          "auth_type": "BodyKey",
                          "api_key": "{{adyen-api-key}}",
                          "key1": "{{adyen_merchant_account}}"
                        }
                      })
                )
            ),
            (
                "Create a merchant connector account under a specific profile" = (
                    value = json!({
                        "connector_type": "payment_processor",
                        "connector_name": "adyen",
                        "connector_account_details": {
                          "auth_type": "BodyKey",
                          "api_key": "{{adyen-api-key}}",
                          "key1": "{{adyen_merchant_account}}"
                        },
                        "profile_id": "{{profile_id}}"
                      })
                )
            ),
            (
                "Create a merchant account with custom connector label" = (
                    value = json!({
                        "connector_type": "payment_processor",
                        "connector_name": "adyen",
                        "connector_label": "EU_adyen",
                        "connector_account_details": {
                          "auth_type": "BodyKey",
                          "api_key": "{{adyen-api-key}}",
                          "key1": "{{adyen_merchant_account}}"
                        }
                      })
                )
            ),
        )
    ),
    responses(
        (status = 200, description = "Merchant Connector Created", body = MerchantConnectorResponse),
        (status = 400, description = "Missing Mandatory fields"),
    ),
    tag = "Merchant Connector Account",
    operation_id = "Create a Merchant Connector",
    security(("api_key" = []))
)]
pub async fn connector_create() {}

/// Connector Account - Create
///
/// Creates a new Connector Account for the merchant account. The connector could be a payment processor/facilitator/acquirer or a provider of specialized services like Fraud/Accounting etc.
#[cfg(feature = "v2")]
#[utoipa::path(
    post,
    path = "/v2/connector-accounts",
    params(
        ("X-Merchant-Id" = String, Header, description = "Merchant ID of the connector account."),
        ("X-Profile-Id" = String, Header, description = "Authenticated business profile. Must match profile_id in the request body."),
    ),
    request_body(
        content = MerchantConnectorCreate,
        examples(
            (
                "Create a merchant connector account with minimal fields" = (
                    value = json!({
                        "connector_type": "payment_processor",
                        "connector_name": "adyen",
                        "profile_id": "{{profile_id}}",
                        "connector_account_details": {
                          "auth_type": "BodyKey",
                          "api_key": "{{adyen-api-key}}",
                          "key1": "{{adyen_merchant_account}}"
                        }
                      })
                )
            ),
            (
                "Create a merchant connector account under a specific profile" = (
                    value = json!({
                        "connector_type": "payment_processor",
                        "connector_name": "adyen",
                        "connector_account_details": {
                          "auth_type": "BodyKey",
                          "api_key": "{{adyen-api-key}}",
                          "key1": "{{adyen_merchant_account}}"
                        },
                        "profile_id": "{{profile_id}}"
                      })
                )
            ),
            (
                "Create a merchant account with custom connector label" = (
                    value = json!({
                        "connector_type": "payment_processor",
                        "connector_name": "adyen",
                        "connector_label": "EU_adyen",
                        "profile_id": "{{profile_id}}",
                        "connector_account_details": {
                          "auth_type": "BodyKey",
                          "api_key": "{{adyen-api-key}}",
                          "key1": "{{adyen_merchant_account}}"
                        }
                      })
                )
            ),
        )
    ),
    responses(
        (status = 200, description = "Merchant Connector Created", body = MerchantConnectorResponse),
        (status = 400, description = "Missing mandatory fields or profile_id does not match X-Profile-Id"),
    ),
    tag = "Merchant Connector Account",
    operation_id = "Create a Merchant Connector",
    security(("admin_api_key" = []), ("jwt_key" = []))
)]
pub async fn connector_create() {}

/// Merchant Connector - Retrieve
///
/// Retrieves details of a Connector account
#[cfg(feature = "v1")]
#[utoipa::path(
    get,
    path = "/account/{account_id}/connectors/{merchant_connector_id}",
    params(
        ("account_id" = String, Path, description = "The merchant ID (`merchant_id` in a payment response)."),
        ("merchant_connector_id" = String, Path, description = "The merchant connector ID (`merchant_connector_id` in `GET /account/{account_id}/connectors`).")
    ),
    responses(
        (status = 200, description = "Merchant Connector retrieved successfully", body = MerchantConnectorResponse),
        (status = 404, description = "Merchant Connector does not exist in records"),
        (status = 401, description = "Unauthorized request")
    ),
    tag = "Merchant Connector Account",
    operation_id = "Retrieve a Merchant Connector",
    security(("api_key" = []))
)]
pub async fn connector_retrieve() {}

/// Connector Account - Retrieve
///
/// Retrieves details of a Connector account
#[cfg(feature = "v2")]
#[utoipa::path(
    get,
    path = "/v2/connector-accounts/{id}",
    params(
        ("id" = i32, Path, description = "The unique identifier for the Merchant Connector")
    ),
    responses(
        (status = 200, description = "Merchant Connector retrieved successfully", body = MerchantConnectorResponse),
        (status = 404, description = "Merchant Connector does not exist in records"),
        (status = 401, description = "Unauthorized request")
    ),
    tag = "Merchant Connector Account",
    operation_id = "Retrieve a Merchant Connector",
    security(("admin_api_key" = []))
)]
pub async fn connector_retrieve() {}

/// Merchant Connector - List
///
/// Lists the merchant's connectors. Use the merchant's `merchant_id` as `account_id`.
///
/// ### Find your IDs
///
/// Get `merchant_id` and `profile_id` from a payment response. With your merchant API key, list profiles at
/// `GET /account/{merchant_id}/business_profile` and find each `merchant_connector_id` and its `profile_id`
/// at `GET /account/{merchant_id}/connectors`.
/// In `POST /routing`, for a connector with `connector_type: payment_processor`, use its `connector_name` as `connector` and include its `merchant_connector_id`.
#[utoipa::path(
    get,
    path = "/account/{account_id}/connectors",
    params(
        ("account_id" = String, Path, description = "The merchant ID (`merchant_id` in a payment response)."),
    ),
    responses(
        (status = 200, description = "Merchant Connector list retrieved successfully", body = Vec<MerchantConnectorListResponse>),
        (status = 404, description = "Merchant Connector does not exist in records"),
        (status = 401, description = "Unauthorized request")
    ),
    tag = "Merchant Connector Account",
    operation_id = "List all Merchant Connectors",
    security(("api_key" = []))
)]
pub async fn connector_list() {}

/// Merchant Connector - Update
///
/// To update an existing Merchant Connector account. Helpful in enabling/disabling different payment methods and other settings for the connector
#[cfg(feature = "v1")]
#[utoipa::path(
    post,
    path = "/account/{account_id}/connectors/{merchant_connector_id}",
    request_body(
        content = MerchantConnectorUpdate,
        examples(
            (
                "Enable card payment method" = (
                    value = json! ({
                        "connector_type": "payment_processor",
                        "payment_methods_enabled": [
                          {
                            "payment_method": "card"
                          }
                        ]
                })
                )
            ),
            (
                "Update webhook secret" = (
                    value = json! ({
                        "connector_webhook_details": {
                            "merchant_secret": "{{webhook_secret}}"
                          }
                    })
                )
            )
        ),
    ),
    params(
        ("account_id" = String, Path, description = "The unique identifier for the merchant account"),
        ("merchant_connector_id" = String, Path, description = "The unique identifier for the Merchant Connector")
    ),
    responses(
        (status = 200, description = "Merchant Connector Updated", body = MerchantConnectorResponse),
        (status = 404, description = "Merchant Connector does not exist in records"),
        (status = 401, description = "Unauthorized request")
    ),
   tag = "Merchant Connector Account",
   operation_id = "Update a Merchant Connector",
   security(("api_key" = []))
)]
pub async fn connector_update() {}

/// Generate the merchant connector webhook token.
///
/// Mints the first webhook token for a connector account that has none; the
/// returned URL is immediately the active one. Rejected when a token is
/// already configured — starting a rotation must be an explicit choice (the
/// rotate endpoint), never the accident of a retried generate. Connector
/// create mints a token automatically, so this endpoint is for accounts
/// created before webhook tokens existed.
#[cfg(feature = "v1")]
#[utoipa::path(
    post,
    path = "/account/{account_id}/connectors/{merchant_connector_id}/webhook-token/generate",
    params(
        ("account_id" = String, Path, description = "The merchant account ID"),
        ("merchant_connector_id" = String, Path, description = "The merchant connector account ID")
    ),
    responses(
        (status = 200, description = "Token generated", body = MerchantConnectorWebhookTokenResponse),
        (status = 400, description = "Webhook token is already configured"),
        (status = 401, description = "Unauthorized request"),
        (status = 404, description = "Merchant connector account not found")
    ),
    tag = "Merchant Connector Account",
    operation_id = "Generate Merchant Connector Webhook Token",
    security(("api_key" = []))
)]
pub async fn connector_webhook_token_generate() {}

/// Rotate the merchant connector webhook token.
///
/// Mints a candidate token into the account's existing token set: the current
/// token keeps authenticating untouched, and the returned URL carries the
/// candidate. Update the connector's configured webhook URL with the returned
/// URL; once the connector is seen calling it — a source-verified webhook, or
/// a webhook whose triggered payment sync succeeds — the candidate becomes the
/// active token and the previous token keeps authenticating as the retiring
/// token until revoked. Candidates beyond the retention bound (2) are dropped
/// oldest-first and stop authenticating immediately. Rejected when the account
/// has no token yet (use the generate endpoint).
#[cfg(feature = "v1")]
#[utoipa::path(
    post,
    path = "/account/{account_id}/connectors/{merchant_connector_id}/webhook-token/rotate",
    params(
        ("account_id" = String, Path, description = "The merchant account ID"),
        ("merchant_connector_id" = String, Path, description = "The merchant connector account ID")
    ),
    responses(
        (status = 200, description = "Token rotated", body = MerchantConnectorWebhookTokenResponse),
        (status = 400, description = "Webhook token is not configured"),
        (status = 401, description = "Unauthorized request"),
        (status = 404, description = "Merchant connector account not found")
    ),
    tag = "Merchant Connector Account",
    operation_id = "Rotate Merchant Connector Webhook Token",
    security(("api_key" = []))
)]
pub async fn connector_webhook_token_rotate() {}

/// Revoke the retiring merchant connector webhook token.
///
/// Ends the rotation grace period: the retiring token stops authenticating.
/// The active token and any candidate tokens are never touched. Call this once
/// the connector has fully switched to the rotated URL (the retiring-token
/// usage metric has gone quiet). The connector account response's
/// `retiring_webhook_url` field shows whether there is anything to revoke.
#[cfg(feature = "v1")]
#[utoipa::path(
    post,
    path = "/account/{account_id}/connectors/{merchant_connector_id}/webhook-token/revoke",
    params(
        ("account_id" = String, Path, description = "The merchant account ID"),
        ("merchant_connector_id" = String, Path, description = "The merchant connector account ID")
    ),
    responses(
        (status = 200, description = "Retiring token revoked", body = MerchantConnectorWebhookTokenRevokeResponse),
        (status = 400, description = "Webhook token is not configured"),
        (status = 401, description = "Unauthorized request"),
        (status = 404, description = "Merchant connector account not found")
    ),
    tag = "Merchant Connector Account",
    operation_id = "Revoke Merchant Connector Webhook Token",
    security(("api_key" = []))
)]
pub async fn connector_webhook_token_revoke() {}

/// Connector Account - Update
///
/// To update an existing Connector account. Helpful in enabling/disabling different payment methods and other settings for the connector
#[cfg(feature = "v2")]
#[utoipa::path(
    put,
    path = "/v2/connector-accounts/{id}",
    request_body(
        content = MerchantConnectorUpdate,
        examples(
            (
                "Enable card payment method" = (
                    value = json! ({
                        "connector_type": "payment_processor",
                        "payment_methods_enabled": [
                          {
                            "payment_method": "card"
                          }
                        ]
                })
                )
            ),
            (
                "Update webhook secret" = (
                    value = json! ({
                        "connector_webhook_details": {
                            "merchant_secret": "{{webhook_secret}}"
                          }
                    })
                )
            )
        ),
    ),
    params(
        ("id" = i32, Path, description = "The unique identifier for the Merchant Connector")
    ),
    responses(
        (status = 200, description = "Merchant Connector Updated", body = MerchantConnectorResponse),
        (status = 404, description = "Merchant Connector does not exist in records"),
        (status = 401, description = "Unauthorized request")
    ),
   tag = "Merchant Connector Account",
   operation_id = "Update a Merchant Connector",
   security(("admin_api_key" = []))
)]
pub async fn connector_update() {}

/// Merchant Connector - Delete
///
/// Delete or Detach a Merchant Connector from Merchant Account
#[cfg(feature = "v1")]
#[utoipa::path(
    delete,
    path = "/account/{account_id}/connectors/{merchant_connector_id}",
    params(
        ("account_id" = String, Path, description = "The unique identifier for the merchant account"),
        ("merchant_connector_id" = String, Path, description = "The unique identifier for the Merchant Connector")
    ),
    responses(
        (status = 200, description = "Merchant Connector Deleted", body = MerchantConnectorDeleteResponse),
        (status = 404, description = "Merchant Connector does not exist in records"),
        (status = 401, description = "Unauthorized request")
    ),
    tag = "Merchant Connector Account",
    operation_id = "Delete a Merchant Connector",
    security(("admin_api_key" = []))
)]
pub async fn connector_delete() {}

/// Merchant Connector - Delete
///
/// Delete or Detach a Merchant Connector from Merchant Account
#[cfg(feature = "v2")]
#[utoipa::path(
    delete,
    path = "/v2/connector-accounts/{id}",
    params(
        ("id" = i32, Path, description = "The unique identifier for the Merchant Connector")
    ),
    responses(
        (status = 200, description = "Merchant Connector Deleted", body = MerchantConnectorDeleteResponse),
        (status = 404, description = "Merchant Connector does not exist in records"),
        (status = 401, description = "Unauthorized request")
    ),
    tag = "Merchant Connector Account",
    operation_id = "Delete a Merchant Connector",
    security(("admin_api_key" = []))
)]
pub async fn connector_delete() {}

/// Configure Connector Webhook - Register
///
/// Setup webhook configuration for an existing Merchant at the connector.
#[cfg(feature = "v1")]
#[utoipa::path(
    post,
    path = "/account/{account_id}/webhooks/{merchant_connector_id}",
    request_body(
        content = ConnectorWebhookRegisterRequest,
        examples(
            (
                "Register a standard webhook" = (
                    value = json! ({
                        "event_type": "standard",
                })
                )
            ),
            (
                "Register  webhook for a specific event" = (
                    value = json! ({
                         "event_type": {
                            "specific_event": "payment_succeeded"
                        }
                    })
                )
            )
        ),
    ),
    params(
        ("account_id" = String, Path, description = "The unique identifier for the merchant account"),
        ("merchant_connector_id" = String, Path, description = "The unique identifier for the Merchant Connector")
    ),
    responses(
        (status = 200, description = "Connector Webhook Registered", body = RegisterConnectorWebhookResponse),
        (status = 401, description = "Unauthorized request")
    ),
    tag = "Merchant Connector Account",
    operation_id = "Register a Connector Webhook",
   security(("api_key" = []))
)]
pub async fn connector_webhook_register() {}

/// Configure Connector Webhook - Register
///
/// List webhooks configured with hyperswitch at the connector
#[cfg(feature = "v1")]
#[utoipa::path(
    get,
    path = "/account/{account_id}/webhooks/{merchant_connector_id}",
    params(
        ("account_id" = String, Path, description = "The unique identifier for the merchant account"),
        ("merchant_connector_id" = String, Path, description = "The unique identifier for the Merchant Connector")
    ),
      responses(
        (status = 200, description = "List of webhooks configured with hyperswitch at the connector", body = ConnectorWebhookListResponse),
        (status = 401, description = "Unauthorized request")
    ),
    tag = "Merchant Connector Account",
    operation_id = "List Connector Webhooks",
    security(("api_key" = []))
)]
pub async fn retrieve_connector_webhook() {}
