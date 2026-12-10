# Connector integrations: guidance for coding agents

Connector PRs receive the most review comments in this repository (~6.7k). The rules below are
what reviewers repeatedly ask for, in addition to the repository-wide [`AGENTS.md`](../../AGENTS.md).
Use a recently reviewed connector (e.g. `connectors/celero.rs` + `celero/transformers.rs`) as the
reference shape, and generate new connectors with `scripts/add_connector.sh` rather than by hand.

## Read the connector's docs, then encode them faithfully

- Every behaviour must be backed by the connector's API docs. Link those docs in the PR
  description, and attach test evidence for every flow you implement (authorize, PSync, capture,
  void, refund, RSync, and 3DS or mandate variants if supported).
- The connector specification must match the docs exactly: supported payment methods, capture
  methods per payment method, refund/mandate support, and supported webhook flows. Reviewers check
  each entry. Use a static array for supported webhook flows, not `LazyLock<Vec<_>>`.
- Mark fields optional or required exactly as the connector does. Don't make an optional field
  required just to simplify code, and don't send `None` or empty values for required ones.
- The connector module must behave the same in test and production environments. Base URLs come
  from `self.base_url(connectors)` / config, never hardcoded.

## Status mapping

- Map every connector status explicitly, with no `_ =>` fallback. Combine statuses that map to the
  same value with `|`.
- In-progress states (`Created`, `New`, `Initiated`, `Processing`, `PENDING`, ...) map to `Pending`.
  Use `Authorizing`, `AuthenticationPending` or `CaptureInitiated` only when that is literally what
  the connector state means.
- Unknown states are never `Charged`/`Authorized`, and never `Failure` either.
- Status depends on the flow. Match on `(flow, status)` when the same connector status means
  different things in auth, capture or refund. `CaptureFailed` is for the capture flow,
  `AuthenticationFailed` is for 3DS authentication failures, and a generic decline is `Failure`.
- Never hardcode a status, and never derive one from a free-form string. Connector statuses are
  enums deserialized from the response.
- PSync/RSync must handle "still pending".
- Webhook events you don't support return `IncomingWebhookEvent::EventNotSupported`. Don't map them
  onto an unrelated payment status.

## Failure responses

- When the status is a failure, return `Err(ErrorResponse { .. })` with the connector's own code,
  message and reason, plus `status_code: item.http_code`.
- If the connector sends no code or message, use `consts::NO_ERROR_CODE` / `consts::NO_ERROR_MESSAGE`
  (from `hyperswitch_interfaces::consts`). Never use `""`, the HTTP status, `"UNKNOWN"` or the whole
  raw body. If the connector has no separate reason, use the message as the reason too.
- Deserialize error bodies into a typed struct in `build_error_response`
  (`res.response.parse_struct("<ExactStructName>")`; the name appears in logs). Handle
  non-JSON bodies with `utils::handle_json_response_deserialization_failure`.
- Use the precise `ConnectorError` variant:
  - `MissingRequiredField { field_name }` for missing input.
  - `NotSupported` / `utils::get_unimplemented_payment_method_error_message("<connector>")` for
    things the connector doesn't support.
  - `NotImplemented` only for flows Hyperswitch hasn't built yet.
  - `WebhookBodyDecodingFailed`, `WebhookSignatureNotFound`, ... for webhook failures.
  - `ResponseDeserializationFailed` / `RequestEncodingFailed` for (de)serialization.

## Amounts

Use the amount conversion framework, never raw numbers:

```rust
// <connector>.rs
pub struct Foo {
    amount_converter: &'static (dyn AmountConvertor<Output = StringMajorUnit> + Sync),
}
// in get_request_body (for EVERY flow that sends an amount: authorize, capture, refund,
// pre-processing, setup mandate, payouts):
let amount = utils::convert_amount(self.amount_converter, req.request.minor_amount, req.request.currency)?;
let connector_router_data = foo::FooRouterData::from((amount, req));
```

- Choose the unit the connector documents: `MinorUnit`, `StringMinorUnit`, `StringMajorUnit` or
  `FloatMajorUnit` (with the matching `*ForConnector` converter). Use it as the field type in the
  request struct.
- No `i64`/`f64`/`String` amount fields, no `get_amount_as_i64()`, and no ad-hoc conversion
  helpers. Use `StringMajorUnit::zero()` for zero.
- Pass the amount to transformers through the `<Connector>RouterData { amount, router_data }`
  wrapper for every flow, so all connectors look the same.

## Request and response building

- Use the `RouterData` getters in `crates/hyperswitch_connectors/src/utils.rs` instead of digging
  through addresses manually. Examples: `get_billing_full_name`, `get_optional_billing_first_name`,
  `get_billing_country`, `is_mandate_payment`, `to_connector_meta`, `get_email`.
- If a field is mandatory for a payment method, raise `MissingRequiredField` **and** add it to
  `crates/payment_methods/src/configs/payment_connector_required_fields.rs`, so the SDK collects it.
- Match `payment_method_data` once. Handle the extra data you need in that same match (use a tuple),
  not in a second `match` on the same value. Put logic in the `TryFrom` impl rather than in thin
  wrapper functions.
- Parse auth with `impl TryFrom<&ConnectorAuthType> for <Connector>AuthType`, and build auth
  headers with `.into_masked()`.
- Don't generate UUIDs or random ids in connector code. Send `connector_request_reference_id`, and
  respect the connector's length limits. Store the connector's identifier as
  `connector_response_reference_id` / `resource_id` from the response.
- Use domain types: `common_enums::Currency`, `CountryAlpha2`, `id_type::*` ids. Don't use
  `api_models` types or `String`.
- Struct hygiene:
  - Request structs derive `Debug, Serialize`; response structs derive `Debug, Deserialize`. Add
    `Clone`, `Default` or `PartialEq` only when used.
  - Use `#[serde(rename_all = "camelCase")]` (or whichever case the connector uses) at struct level.
  - Add `#[serde(skip_serializing_if = "Option::is_none")]` on optional request fields.
  - Remove structs and fields you don't use.
- Wrap every sensitive field in `Secret` (cardholder name, email (`pii::Email`), phone, address
  lines, account and IBAN numbers, tokens, customer ids). Never `peek()` PII just to re-wrap it.
  Pass the `Secret` through.

## Registration and ordering

- Add the connector in alphabetical order everywhere it is listed:
  - `connectors.rs`, `default_implementations.rs`, `default_implementations_v2.rs`
  - the `Connector` / `RoutableConnectors` enums and settings structs
  - `config/*.toml`, `crates/connector_configs/toml/*.toml`
  - the Cypress `Utils.js`
- Add base URLs to every environment's config, with no sandbox URLs in `production.toml`, and keep
  the trailing slash consistent with the other entries.
