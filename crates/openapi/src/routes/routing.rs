#[cfg(feature = "v1")]
/// Routing - Create
///
/// Creates an inactive routing config. Include `name`, `description`, `profile_id` and `algorithm`.
/// To activate it for payments, use the returned `id` in `POST /routing/{routing_algorithm_id}/activate`
/// and send `{}` with `Content-Type: application/json`.
/// The priority example applies to eligible payments for the profile, including non-card payments.
///
/// ### Find your IDs
///
/// Look for `merchant_id` and `profile_id` in a payment response. With your merchant API key, use
/// `GET /account/{merchant_id}/business_profile` to list profiles and `GET /account/{merchant_id}/connectors`
/// to find each processor's `merchant_connector_id` and `profile_id`. Replace the example IDs with those for your profile.
#[utoipa::path(
    post,
    path = "/routing",
    request_body(
        content = RoutingCreateRequest,
        example = json!({
            "name": "authorize_net_priority",
            "description": "Prioritize Authorize.net",
            "profile_id": "pro_...",
            "algorithm": {
                "type": "priority",
                "data": [{"connector": "authorizedotnet", "merchant_connector_id": "mca_..."}]
            }
        })
    ),
    responses(
        (status = 200, description = "Routing config created. Use its `id` to activate it.", body = RoutingDictionaryRecord),
        (status = 400, description = "Malformed request. A missing required field such as `description` or `profile_id` returns `IR_04`."),
        (status = 500, description = "Internal server error"),
        (status = 404, description = "Resource missing"),
        (status = 422, description = "Unprocessable request"),
        (status = 403, description = "Forbidden"),
    ),
   params(
       (
           "X-Connected-Merchant-Id" = Option<String>, Header,
           description = "Merchant ID of the connected merchant on whose behalf the operation is performed. \
            Required when authenticating with a platform merchant's API key. \
            Standard and connected merchants must not send it.",
           example = "merchant_abc"
       )
   ),
   tag = "Routing",
   operation_id = "Create a routing config",
   security(("api_key" = []), ("jwt_key" = []))
)]
#[deprecated]
pub async fn routing_create_config() {}

#[cfg(feature = "v2")]
/// Routing - Create
///
/// Create a routing algorithm
#[utoipa::path(
    post,
    path = "/v2/routing-algorithms",
    request_body = RoutingConfigRequest,
    responses(
        (status = 200, description = "Routing Algorithm created", body = RoutingDictionaryRecord),
        (status = 400, description = "Request body is malformed"),
        (status = 500, description = "Internal server error"),
        (status = 404, description = "Resource missing"),
        (status = 422, description = "Unprocessable request"),
        (status = 403, description = "Forbidden"),
    ),
   tag = "Routing",
   operation_id = "Create a routing algorithm",
   security(("api_key" = []), ("jwt_key" = []))
)]
pub async fn routing_create_config() {}

#[cfg(feature = "v1")]
/// Routing - Activate config
///
/// Activates a routing config for its profile. For payments, send `{}` with `Content-Type: application/json`.
/// Omitting the body can return `400` `IR_06`.
/// To check activation, look for the config's `id` in `GET /routing/active?profile_id={profile_id}`.
///
/// ### Find your IDs
///
/// Get `merchant_id` and `profile_id` from a payment response. With your merchant API key, list profiles at
/// `GET /account/{merchant_id}/business_profile` and find each `merchant_connector_id` and its `profile_id`
/// at `GET /account/{merchant_id}/connectors`.
#[utoipa::path(
    post,
    path = "/routing/{routing_algorithm_id}/activate",
    request_body(
        content = RoutingActivatePayload,
        example = json!({})
    ),
    params(
        ("routing_algorithm_id" = String, Path, description = "The `id` returned by `POST /routing`."),
        (
            "X-Connected-Merchant-Id" = Option<String>, Header,
            description = "Merchant ID of the connected merchant on whose behalf the operation is performed. \
            Required when authenticating with a platform merchant's API key. \
            Standard and connected merchants must not send it.",
            example = "merchant_abc"
        )
    ),
    responses(
        (status = 200, description = "Routing config activated", body = RoutingDictionaryRecord),
        (status = 500, description = "Internal server error"),
        (status = 404, description = "Resource missing"),
        (status = 400, description = "Bad request")
    ),
   tag = "Routing",
   operation_id = "Activate a routing config",
   security(("api_key" = []), ("jwt_key" = []))
)]
#[deprecated]
pub async fn routing_link_config() {}

#[cfg(feature = "v1")]
/// Routing - Retrieve
///
/// Retrieve a routing algorithm
///
/// ### Find your IDs
///
/// Get `merchant_id` and `profile_id` from a payment response. With your merchant API key, list profiles at
/// `GET /account/{merchant_id}/business_profile` and find each `merchant_connector_id` and its `profile_id`
/// at `GET /account/{merchant_id}/connectors`.
#[utoipa::path(
    get,
    path = "/routing/{routing_algorithm_id}",
    params(
        ("routing_algorithm_id" = String, Path, description = "The unique identifier for a config"),
        (
            "X-Connected-Merchant-Id" = Option<String>, Header,
            description = "Merchant ID of the connected merchant on whose behalf the operation is performed. \
            Required when authenticating with a platform merchant's API key. \
            Standard and connected merchants must not send it.",
            example = "merchant_abc"
        )
    ),
    responses(
        (status = 200, description = "Successfully fetched routing config", body = MerchantRoutingAlgorithm),
        (status = 500, description = "Internal server error"),
        (status = 404, description = "Resource missing"),
        (status = 403, description = "Forbidden")
    ),
   tag = "Routing",
   operation_id = "Retrieve a routing config",
   security(("api_key" = []), ("jwt_key" = []))
)]
#[deprecated]
pub async fn routing_retrieve_config() {}

#[cfg(feature = "v2")]
/// Routing - Retrieve
///
/// Retrieve a routing algorithm with its algorithm id
#[utoipa::path(
    get,
    path = "/v2/routing-algorithms/{id}",
    params(
        ("id" = String, Path, description = "The unique identifier for a routing algorithm"),
    ),
    responses(
        (status = 200, description = "Successfully fetched routing algorithm", body = MerchantRoutingAlgorithm),
        (status = 500, description = "Internal server error"),
        (status = 404, description = "Resource missing"),
        (status = 403, description = "Forbidden")
    ),
   tag = "Routing",
   operation_id = "Retrieve a routing algorithm with its algorithm id",
   security(("api_key" = []), ("jwt_key" = []))
)]
pub async fn routing_retrieve_config() {}

#[cfg(feature = "v1")]
/// Routing - List
///
/// List routing configs with a positive `limit`, for example `GET /routing?limit=10`.
/// Omitting `limit` returns `[]` even when configs exist. To check which configs are active for one
/// profile, use `GET /routing/active?profile_id={profile_id}`. For its fallback order, use
/// `GET /routing/default/profile` with the `X-Profile-Id` header.
///
/// ### Find your IDs
///
/// Look for `merchant_id` and `profile_id` in a payment response. With your merchant API key, use
/// `GET /account/{merchant_id}/business_profile` to list profiles and `GET /account/{merchant_id}/connectors`
/// to find each processor's `merchant_connector_id` and `profile_id`.
#[utoipa::path(
    get,
    path = "/routing",
    params(
        ("limit" = Option<u16>, Query, description = "Maximum records to return. Defaults to 0. Use a positive value such as 10."),
        ("offset" = Option<u8>, Query, description = "The record offset from which to start gathering of results"),
        ("transaction_type" = Option<TransactionType>, Query, description = "The transaction type to list. Defaults to `payment`."),
        (
            "X-Connected-Merchant-Id" = Option<String>, Header,
            description = "Merchant ID of the connected merchant on whose behalf the operation is performed. \
            Required when authenticating with a platform merchant's API key. \
            Standard and connected merchants must not send it.",
            example = "merchant_abc"
        )
    ),
    responses(
        (status = 200, description = "Successfully fetched routing configs", body = Vec<RoutingDictionaryRecord>),
        (status = 500, description = "Internal server error"),
        (status = 404, description = "Resource missing")
    ),
   tag = "Routing",
   operation_id = "List routing configs",
   security(("api_key" = []), ("jwt_key" = []))
)]
#[deprecated]
pub async fn list_routing_configs() {}

#[cfg(feature = "v1")]
/// Routing - Deactivate
///
/// Deactivates the routing config for a profile. For payments, send the profile ID in the JSON body.
/// Use `GET /routing/active?profile_id={profile_id}` to check which configs are active.
///
/// ### Find your IDs
///
/// Get `merchant_id` and `profile_id` from a payment response. With your merchant API key, list profiles at
/// `GET /account/{merchant_id}/business_profile` and find each `merchant_connector_id` and its `profile_id`
/// at `GET /account/{merchant_id}/connectors`.
#[utoipa::path(
    post,
    path = "/routing/deactivate",
    request_body(
        content = RoutingConfigRequest,
        example = json!({"profile_id": "pro_..."})
    ),
    responses(
        (status = 200, description = "Successfully deactivated routing config", body = RoutingDictionaryRecord),
        (status = 500, description = "Internal server error"),
        (status = 400, description = "Malformed request"),
        (status = 403, description = "Malformed request"),
        (status = 422, description = "Unprocessable request")
    ),
   params(
       (
           "X-Connected-Merchant-Id" = Option<String>, Header,
           description = "Merchant ID of the connected merchant on whose behalf the operation is performed. \
            Required when authenticating with a platform merchant's API key. \
            Standard and connected merchants must not send it.",
           example = "merchant_abc"
       )
   ),
   tag = "Routing",
   operation_id = "Deactivate a routing config",
   security(("api_key" = []), ("jwt_key" = []))
)]
#[deprecated]
pub async fn routing_unlink_config() {}

#[cfg(feature = "v1")]
/// Routing - Update Default Config
///
/// Update the default fallback config. To read the fallback order for one profile, use
/// `GET /routing/default/profile` with the `X-Profile-Id` header. This path (`/routing/default`) accepts POST only.
///
/// ### Find your IDs
///
/// Get `merchant_id` and `profile_id` from a payment response. With your merchant API key, list profiles at
/// `GET /account/{merchant_id}/business_profile` and find each `merchant_connector_id` and its `profile_id`
/// at `GET /account/{merchant_id}/connectors`.
#[utoipa::path(
    post,
    path = "/routing/default",
    request_body = Vec<RoutableConnectorChoice>,
    responses(
        (status = 200, description = "Successfully updated default config", body = Vec<RoutableConnectorChoice>),
        (status = 500, description = "Internal server error"),
        (status = 400, description = "Malformed request"),
        (status = 422, description = "Unprocessable request")
    ),
   params(
       (
           "X-Connected-Merchant-Id" = Option<String>, Header,
           description = "Merchant ID of the connected merchant on whose behalf the operation is performed. \
            Required when authenticating with a platform merchant's API key. \
            Standard and connected merchants must not send it.",
           example = "merchant_abc"
       )
   ),
   tag = "Routing",
   operation_id = "Update default fallback config",
   security(("api_key" = []), ("jwt_key" = []))
)]
#[deprecated]
pub async fn routing_update_default_config() {}

#[cfg(feature = "v1")]
/// Routing - Retrieve Default Config
///
/// Retrieve default fallback config
#[utoipa::path(
    get,
    path = "/routing/default",
    responses(
        (status = 200, description = "Successfully retrieved default config", body = Vec<RoutableConnectorChoice>),
        (status = 500, description = "Internal server error")
    ),
   params(
       (
           "X-Connected-Merchant-Id" = Option<String>, Header,
           description = "Merchant ID of the connected merchant on whose behalf the operation is performed. \
            Required when authenticating with a platform merchant's API key. \
            Standard and connected merchants must not send it.",
           example = "merchant_abc"
       )
   ),
   tag = "Routing",
   operation_id = "Retrieve default fallback config",
   security(("api_key" = []), ("jwt_key" = []))
)]
#[deprecated]
pub async fn routing_retrieve_default_config() {}

#[cfg(feature = "v1")]
/// Routing - Retrieve Config
///
/// Lists active routing configs. Use `profile_id` to restrict the list to one profile.
/// The response is `[]` when there are no matching active configs. To retrieve a profile's
/// fallback order, use `GET /routing/default/profile` with the `X-Profile-Id` header.
///
/// ### Find your IDs
///
/// Get `merchant_id` and `profile_id` from a payment response. With your merchant API key, list profiles at
/// `GET /account/{merchant_id}/business_profile` and find each `merchant_connector_id` and its `profile_id`
/// at `GET /account/{merchant_id}/connectors`.
#[utoipa::path(
    get,
    path = "/routing/active",
    params(
        ("profile_id" = Option<String>, Query, description = "The unique identifier for a merchant profile"),
        ("transaction_type" = Option<TransactionType>, Query, description = "The transaction type to list. Defaults to `payment`."),
        (
            "X-Connected-Merchant-Id" = Option<String>, Header,
            description = "Merchant ID of the connected merchant on whose behalf the operation is performed. \
            Required when authenticating with a platform merchant's API key. \
            Standard and connected merchants must not send it.",
            example = "merchant_abc"
        )
    ),
    responses(
        (status = 200, description = "Successfully retrieved active config", body = Vec<RoutingDictionaryRecord>),
        (status = 500, description = "Internal server error"),
        (status = 404, description = "Resource missing"),
        (status = 403, description = "Forbidden")
    ),
   tag = "Routing",
   operation_id = "Retrieve active config",
   security(("api_key" = []), ("jwt_key" = []))
)]
#[deprecated]
pub async fn routing_retrieve_linked_config() {}

#[cfg(feature = "v1")]
/// Routing - Retrieve Default For Profile
///
/// Returns the fallback processor order. With a merchant API key, send `X-Profile-Id` to select a profile.
/// Omitting the header returns the merchant's fallback order.
///
/// ### Find your IDs
///
/// Look for `merchant_id` and `profile_id` in a payment response. Use `GET /account/{merchant_id}/business_profile`
/// to list profiles and `GET /account/{merchant_id}/connectors` to match each `merchant_connector_id` to its `profile_id`.
#[utoipa::path(
    get,
    path = "/routing/default/profile",
    responses(
        (status = 200, description = "Processors in fallback order", body = Vec<RoutableConnectorChoice>),
        (status = 500, description = "Internal server error"),
        (status = 404, description = "Resource missing")
    ),
   params(
       ("X-Profile-Id" = Option<String>, Header, description = "Profile whose fallback order to retrieve with a merchant API key."),
       (
           "X-Connected-Merchant-Id" = Option<String>, Header,
           description = "Merchant ID of the connected merchant on whose behalf the operation is performed. \
            Required when authenticating with a platform merchant's API key. \
            Standard and connected merchants must not send it.",
           example = "merchant_abc"
       )
   ),
   tag = "Routing",
   operation_id = "Retrieve default fallback order",
   security(("api_key" = []), ("jwt_key" = []))
)]
#[deprecated]
pub async fn routing_retrieve_default_config_for_profiles() {}

#[cfg(feature = "v1")]
/// Routing - Update Default For Profile
///
/// Updates the fallback order for one profile. Read the current list with `GET /routing/default/profile`
/// and the `X-Profile-Id` header. Send the same connectors in the new order.
///
/// ### Find your IDs
///
/// Look for `merchant_id` and `profile_id` in a payment response. Use `GET /account/{merchant_id}/business_profile`
/// to list profiles and `GET /account/{merchant_id}/connectors` to match each `merchant_connector_id` to its `profile_id`.
#[utoipa::path(
    post,
    path = "/routing/default/profile/{profile_id}",
    request_body = Vec<RoutableConnectorChoice>,
    params(
        ("profile_id" = String, Path, description = "The unique identifier for a profile"),
        (
            "X-Connected-Merchant-Id" = Option<String>, Header,
            description = "Merchant ID of the connected merchant on whose behalf the operation is performed. \
            Required when authenticating with a platform merchant's API key. \
            Standard and connected merchants must not send it.",
            example = "merchant_abc"
        )
    ),
    responses(
        (status = 200, description = "Successfully updated default config for profile", body = ProfileDefaultRoutingConfig),
        (status = 500, description = "Internal server error"),
        (status = 404, description = "Resource missing"),
        (status = 400, description = "Malformed request"),
        (status = 422, description = "Unprocessable request"),
        (status = 403, description = "Forbidden"),
    ),
   tag = "Routing",
   operation_id = "Update default fallback order for a profile",
   security(("api_key" = []), ("jwt_key" = []))
)]
#[deprecated]
pub async fn routing_update_default_config_for_profile() {}

#[cfg(feature = "v1")]
/// Routing - Toggle success based dynamic routing for profile
///
/// Create a success based dynamic routing algorithm
///
/// ### Find your IDs
///
/// Get `merchant_id` and `profile_id` from a payment response. With your merchant API key, list profiles at
/// `GET /account/{merchant_id}/business_profile` and find each `merchant_connector_id` and its `profile_id`
/// at `GET /account/{merchant_id}/connectors`. Use `merchant_id` as `account_id`.
#[utoipa::path(
    post,
    path = "/account/{account_id}/business_profile/{profile_id}/dynamic_routing/success_based/toggle",
    params(
        ("account_id" = String, Path, description = "Merchant id"),
        ("profile_id" = String, Path, description = "Profile id under which Dynamic routing needs to be toggled"),
        ("enable" = DynamicRoutingFeatures, Query, description = "Feature to enable for success based routing"),
    ),
    responses(
        (status = 200, description = "Routing Algorithm created", body = RoutingDictionaryRecord),
        (status = 400, description = "Request body is malformed"),
        (status = 500, description = "Internal server error"),
        (status = 404, description = "Resource missing"),
        (status = 422, description = "Unprocessable request"),
        (status = 403, description = "Forbidden"),
    ),
   tag = "Routing",
   operation_id = "Toggle success based dynamic routing algorithm",
   security(("api_key" = []), ("jwt_key" = []))
)]
pub async fn toggle_success_based_routing() {}

#[cfg(feature = "v1")]
/// Routing - Auth Rate Based
///
/// Create a success based dynamic routing algorithm
///
/// ### Find your IDs
///
/// Get `merchant_id` and `profile_id` from a payment response. With your merchant API key, list profiles at
/// `GET /account/{merchant_id}/business_profile` and find each `merchant_connector_id` and its `profile_id`
/// at `GET /account/{merchant_id}/connectors`. Use `merchant_id` as `account_id`.
#[utoipa::path(
    post,
    path = "/account/{account_id}/business_profile/{profile_id}/dynamic_routing/success_based/create",
    request_body = SuccessBasedRoutingConfig,
    params(
        ("account_id" = String, Path, description = "Merchant id"),
        ("profile_id" = String, Path, description = "Profile id under which Dynamic routing needs to be created"),
        ("enable" = DynamicRoutingFeatures, Query, description = "Feature to enable for success based routing"),
        (
            "X-Connected-Merchant-Id" = Option<String>, Header,
            description = "Merchant ID of the connected merchant on whose behalf the operation is performed. \
            Required when authenticating with a platform merchant's API key. \
            Standard and connected merchants must not send it.",
            example = "merchant_abc"
        )
    ),
    responses(
        (status = 200, description = "Routing Algorithm created", body = RoutingDictionaryRecord),
        (status = 400, description = "Request body is malformed"),
        (status = 500, description = "Internal server error"),
        (status = 404, description = "Resource missing"),
        (status = 422, description = "Unprocessable request"),
        (status = 403, description = "Forbidden"),
    ),
   tag = "Routing",
   operation_id = "Create success based dynamic routing algorithm",
   security(("api_key" = []), ("jwt_key" = []))
)]
#[deprecated]
pub async fn create_success_based_routing() {}

#[cfg(feature = "v1")]
/// Routing - Toggle elimination routing for profile
///
/// Create a elimination based dynamic routing algorithm
///
/// ### Find your IDs
///
/// Get `merchant_id` and `profile_id` from a payment response. With your merchant API key, list profiles at
/// `GET /account/{merchant_id}/business_profile` and find each `merchant_connector_id` and its `profile_id`
/// at `GET /account/{merchant_id}/connectors`. Use `merchant_id` as `account_id`.
#[utoipa::path(
    post,
    path = "/account/{account_id}/business_profile/{profile_id}/dynamic_routing/elimination/toggle",
    params(
        ("account_id" = String, Path, description = "Merchant id"),
        ("profile_id" = String, Path, description = "Profile id under which Dynamic routing needs to be toggled"),
        ("enable" = DynamicRoutingFeatures, Query, description = "Feature to enable for elimination based routing"),
    ),
    responses(
        (status = 200, description = "Routing Algorithm created", body = RoutingDictionaryRecord),
        (status = 400, description = "Request body is malformed"),
        (status = 500, description = "Internal server error"),
        (status = 404, description = "Resource missing"),
        (status = 422, description = "Unprocessable request"),
        (status = 403, description = "Forbidden"),
    ),
   tag = "Routing",
   operation_id = "Toggle elimination routing algorithm",
   security(("api_key" = []), ("jwt_key" = []))
)]
pub async fn toggle_elimination_routing() {}

#[cfg(feature = "v1")]
/// Routing - Elimination
///
/// Create a elimination based dynamic routing algorithm
///
/// ### Find your IDs
///
/// Get `merchant_id` and `profile_id` from a payment response. With your merchant API key, list profiles at
/// `GET /account/{merchant_id}/business_profile` and find each `merchant_connector_id` and its `profile_id`
/// at `GET /account/{merchant_id}/connectors`. Use `merchant_id` as `account_id`.
#[utoipa::path(
    post,
    path = "/account/{account_id}/business_profile/{profile_id}/dynamic_routing/elimination/create",
    request_body = EliminationRoutingConfig,
    params(
        ("account_id" = String, Path, description = "Merchant id"),
        ("profile_id" = String, Path, description = "Profile id under which Dynamic routing needs to be created"),
        ("enable" = DynamicRoutingFeatures, Query, description = "Feature to enable for elimination based routing"),
        (
            "X-Connected-Merchant-Id" = Option<String>, Header,
            description = "Merchant ID of the connected merchant on whose behalf the operation is performed. \
            Required when authenticating with a platform merchant's API key. \
            Standard and connected merchants must not send it.",
            example = "merchant_abc"
        )
    ),
    responses(
        (status = 200, description = "Routing Algorithm created", body = RoutingDictionaryRecord),
        (status = 400, description = "Request body is malformed"),
        (status = 500, description = "Internal server error"),
        (status = 404, description = "Resource missing"),
        (status = 422, description = "Unprocessable request"),
        (status = 403, description = "Forbidden"),
    ),
   tag = "Routing",
   operation_id = "Create elimination routing algorithm",
   security(("api_key" = []), ("jwt_key" = []))
)]
#[deprecated]
pub async fn create_elimination_routing() {}

#[cfg(feature = "v1")]
/// Routing - Toggle Contract routing for profile
///
/// Create a Contract based dynamic routing algorithm
///
/// ### Find your IDs
///
/// Get `merchant_id` and `profile_id` from a payment response. With your merchant API key, list profiles at
/// `GET /account/{merchant_id}/business_profile` and find each `merchant_connector_id` and its `profile_id`
/// at `GET /account/{merchant_id}/connectors`. Use `merchant_id` as `account_id`.
#[utoipa::path(
    post,
    path = "/account/{account_id}/business_profile/{profile_id}/dynamic_routing/contracts/toggle",
    params(
        ("account_id" = String, Path, description = "Merchant id"),
        ("profile_id" = String, Path, description = "Profile id under which Dynamic routing needs to be toggled"),
        ("enable" = DynamicRoutingFeatures, Query, description = "Feature to enable for contract based routing"),
        (
            "X-Connected-Merchant-Id" = Option<String>, Header,
            description = "Merchant ID of the connected merchant on whose behalf the operation is performed. \
            Required when authenticating with a platform merchant's API key. \
            Standard and connected merchants must not send it.",
            example = "merchant_abc"
        )
    ),
    request_body = ContractBasedRoutingConfig,
    responses(
        (status = 200, description = "Routing Algorithm created", body = RoutingDictionaryRecord),
        (status = 400, description = "Request body is malformed"),
        (status = 500, description = "Internal server error"),
        (status = 404, description = "Resource missing"),
        (status = 422, description = "Unprocessable request"),
        (status = 403, description = "Forbidden"),
    ),
   tag = "Routing",
   operation_id = "Toggle contract routing algorithm",
   security(("api_key" = []), ("jwt_key" = []))
)]
pub async fn contract_based_routing_setup_config() {}
