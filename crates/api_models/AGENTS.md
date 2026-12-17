# Public API types (`api_models`): guidance for coding agents

Types in this crate define the merchant-facing contract and generate the OpenAPI spec and the
published API reference. These rules come from recurring review comments and apply in addition to
the repository-wide [`AGENTS.md`](../../AGENTS.md).

## Never break the contract

- Don't rename fields, change their casing (`rename_all`), change types, make optional request
  fields required, remove response fields, or change enum serialization. Add a new optional field
  instead and deprecate the old one in its doc comment.
- In requests, use `Option<bool>` for flags so "not sent" can be told apart from `false`. Apply the
  default (usually `false`) when converting to the domain model, not in `api_models`.
- Don't silently stop honouring an input (body field, query param or header) that existing
  integrations send.

## Document every field

- Every public request/response field needs a `///` doc comment: what it is, when it is
  required, units, and allowed values. It ends up in the public API reference, so use proper
  grammar and product names (`Apple Pay`, `Google Pay`). Make sure the comment sits on the right
  field after you move code around.
- Add `#[schema(...)]` attributes that match the wire format:
  - `value_type` for wrapped types: `Secret<String>` → `String`, `MinorUnit` → `i64`,
    `Option<..>` when optional, and the enum name for re-exported enums.
  - `example = ...` with a realistic value, plus `default = ...`, `max_length`, etc. where relevant.
- Use doc comments, not `//` comments, on API structs. Regular comments don't reach the spec.

## Register and regenerate

- Register new request, response and enum types in `crates/openapi/src/openapi.rs` and/or
  `crates/openapi/src/openapi_v2.rs`, along with the route docs in `crates/openapi/src/routes/`.
- Regenerate and commit the specs (CI fails if they are stale):
  `cargo run -p openapi --features v1 && cargo run -p openapi --features v2`. Check the
  generated diff for the required fields, query vs body parameters, and HTTP methods.
- Put the `ApiEventMetric` impls for new types in `crates/api_models/src/events/<module>.rs`.

## Types

- Use typed ids (`id_type::*`), `common_enums` enums, `MinorUnit`, `PrimitiveDateTime` and
  `url::Url` instead of `String`/`i64`.
- Wrap PII in `Secret` (`pii::Email`, `Secret<String>`, `pii::SecretSerdeValue` for free-form JSON).
- Request types derive `Deserialize` and response types derive `Serialize`. Don't derive the other
  direction unless something needs it.
- Query-parameter structs are named `*QueryParams` (or follow their siblings' naming), and path
  parameters use typed ids.
- `api_models` must stay free of `router_env` and storage concerns. Logging and validation that
  need app state belong in `router`.
