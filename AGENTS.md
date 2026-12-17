# Guidance for coding agents working on Hyperswitch

These rules are distilled from ~27k human review comments left on ~10.8k pull requests in this
repository (2022 – 2026). Each rule is something maintainers have had to point out repeatedly.
Follow them so reviewers don't have to. Rules are grouped by topic, and within a group the most
frequently raised come first.

Area-specific guidance lives next to the code and applies in addition to this file:

- Connector integrations: [`crates/hyperswitch_connectors/AGENTS.md`](crates/hyperswitch_connectors/AGENTS.md)
- Public API types / OpenAPI: [`crates/api_models/AGENTS.md`](crates/api_models/AGENTS.md)
- Cypress tests: [`cypress-tests/AGENTS.md`](cypress-tests/AGENTS.md)

## Before you push

- Format with `just fmt` (nightly rustfmt) and lint with `just clippy`; also run `just clippy_v2`
  when you touch code under `#[cfg(feature = "v2")]`. CI runs clippy with `-D warnings` and a
  `typos` spell check.
- The workspace denies `unwrap_used`, `expect_used`, `indexing_slicing`, `as_conversions`, `panic`,
  `todo`, `unimplemented`, `print_stdout`, `dbg_macro`, `large_futures`, `mod_module_files` and
  more (see `[workspace.lints.clippy]` in `Cargo.toml`). Fix the code; don't add `#[allow(...)]`.
  If an allow is truly unavoidable, put it on the smallest expression and say why.
- Keep the diff to what the PR is about. Revert incidental whitespace, reordering, re-wording,
  `Option`-ness or type changes, local `development.toml` tweaks, editor files, and unrelated
  refactors (open a separate PR). Never edit a migration that has already been merged.
- Remove commented-out code, debugging logs/prints, "check this" notes, and anything unused
  (functions, DB queries, structs, derives, imports, consts) before review.
- PR title follows conventional commits (`feat(connector): ...`, `fix(payments): ...`). Fill in the
  PR template: motivation, what changed, and how it was tested (requests/responses, screenshots,
  test results). Call out behaviour during a staggered deployment when old and new versions run
  side by side.

## Error handling

- Every `change_context(ApiErrorResponse::InternalServerError)` (or any internal-error variant)
  must be followed by `.attach_printable("...")` / `.attach_printable_lazy(|| ...)` describing the
  operation that failed. This is the single most repeated review comment.
- Make the context message accurate for *this* call site. Copy-pasted messages that name the wrong
  entity or operation get flagged.
- Don't swallow errors. `Err(_) => ...`, `.ok()`, `let _ = ...`, `.unwrap_or(0)`,
  `.unwrap_or_default()` on a fallible result all hide failures. Propagate with `?`. If ignoring is
  intentional, log first and say why:

  ```rust
  let parsed = value
      .parse_value::<Foo>("Foo")
      .inspect_err(|err| logger::warn!(error = ?err, "Failed to parse Foo, continuing without it"))
      .ok();
  ```

  When only "not found" is acceptable, match that variant and propagate every other error.
- Pick the error variant that describes what happened:
  - `MissingRequiredField { field_name }` / `MissingRequiredFields` for absent input.
  - `InvalidRequestData { message }` for bad input, with a message that tells the merchant what to fix.
  - `*NotFound { id }` only when the id came from the request.
  - If we looked up a row by an id *we* stored and it's missing, that is a 5xx (or `None`), not a 404.
- Use 4xx for caller mistakes and 5xx for our failures (DB errors, failing to (de)serialize our own
  data, missing internal config). A business outcome such as a failed payout is not a 400. Follow
  the error-code catalogue in the API reference (`IR_xx`, `HE_xx`, ...) when adding API errors.
- List/count queries returning nothing is not `NotFound`. An empty `Vec` or `0` is a valid result.
- Don't use `ApiErrorResponse` in domain models or storage layers. Return the layer's own error and
  let the caller map it.
- Idioms:
  - Use `?` instead of `return Err(...)`.
  - Use `inspect_err` (not `map_err`) when you only want to log.
  - Use `CustomResult<T, E>` / `RouterResult<T>` instead of `Result<T, Report<E>>`.
  - Use `.switch()` on results that already have the right conversion.
- Side-path failures (analytics events, logging payloads, shadow comparisons) must not fail the API
  call. Log and continue.

## Types and data modelling

- Use the strongest type available instead of `String`/`i64`/`serde_json::Value`:
  - `common_utils::id_type::*` ids (`MerchantId`, `ProfileId`, `PaymentId`, `MerchantConnectorAccountId`, ...), including in `web::Path` extractors.
  - Existing `common_enums` enums for statuses, currencies, countries, payment methods.
  - `MinorUnit` for amounts, `PrimitiveDateTime` for timestamps, `url::Url` for URLs.
  - A typed struct (wrapped in `Secret`) instead of a raw JSON value.
- Don't make a field `Option` if it is always populated. Carry the non-optional type through
  the domain layer so callers don't have to handle `None`. Keep optionality consistent across
  related fields, and group fields that are always present together into one `Option<Struct>`.
- Don't paper over missing data with `unwrap_or_default()` on strings, ids or amounts sent to
  connectors or stored. Keep it optional or raise `MissingRequiredField`.
- Use unsigned types for non-negative values (`u32` and `i64::from(..)`), and `TryFrom` (not `as`)
  for narrowing.
- Prefer a struct over a tuple type alias, and destructure tuples (`let (prefix, key) = ...`)
  instead of `.0`/`.1`.
- Reuse existing domain/model structs instead of defining look-alikes. Don't add `*V2`-suffixed
  types; gate the same name with `#[cfg(feature = "v1")]` / `#[cfg(feature = "v2")]`.
- Derive only what is used (`Clone`, `Default`, `PartialEq`, `Serialize`, ...). Derive `Copy` on
  unit-only enums. Don't add `#[serde(default)]` to `Option` fields.

## Secrets and PII

- Wrap sensitive values in `masking::Secret<..>`. This covers:
  - names, emails (`pii::Email`), phone numbers, addresses, IPs (`Secret<String, IpAddress>`)
  - bank account / IBAN / routing numbers, card data, cryptograms, tokens, mandate ids
  - connector customer ids, API keys and secrets
  - merchant-supplied free-form JSON (`pii::SecretSerdeValue`)
- Don't over-mask non-sensitive identifiers (request ids, trace ids, `merchant_id`, enums).
- `cards::CardNumber` is already masked; pass it through rather than `Secret::new(card.to_string())`.
- Use `peek()` to borrow the inner value and `expose()` only when consuming it. Mark header
  values that carry credentials with `.into_masked()`.
- Never log, `format!("{:?}")`, or put into error messages a value that isn't masked. Don't leak
  internal storage keys or implementation details in API errors.
- Use proper RNGs (`rand`) or `common_utils` id generators for secrets and ids, not timestamps.

## Logging

- Use `router_env::logger` (`logger::info!`, `logger::error!`, ...). Don't use `tracing::` macros
  directly, `println!` or `dbg!`.
- Log in key-value form so the values are labelled: `logger::error!(error = ?err, "Failed to X")`,
  `logger::info!(?send_email_result)`. Unlabelled positional `{:?}, {:?}` output is unreadable.
- Connector error responses are expected traffic. Log them at `debug`/`info`, not `error` (error
  level feeds alerting).
- Don't duplicate logging that already happens centrally. Connector requests and responses are
  logged by the HTTP client layer, and `attach_printable` context already shows up in logs.
- When discarding an error or hitting an unexpected enum value, log what you got before moving on.
- Put `#[instrument(skip_all)]` on `router::db` interface methods, not on `diesel_models` query
  functions.

## Code structure and reuse

- Search before you write. Most helpers you need already exist:
  - `common_utils::ext_traits` (`parse_struct`, `parse_value`, `encode_to_value`, `get_required_value`)
  - connector `utils` getters
  - consts (`consts::BASE64_ENGINE`, header name consts, `generate_id`)
  - existing DB lookups and impls

  Reviewers reject near-duplicate functions. Extend the existing one, possibly with an extra
  optional parameter.
- Put logic about a type on the type: an `impl` method (`status.is_success()`,
  `request.validate()`), or a `From`/`TryFrom` impl (`ForeignFrom`/`ForeignTryFrom` across
  crates). Don't write free `get_x_from_y` functions.
- Don't mutate shared state in helpers. Functions shouldn't take `&mut PaymentData`, `&mut D` or
  `&mut` settings and mutate them. Compute and return a value, and apply it in one place (the
  payments core). Avoid `let mut x = y.clone(); x.f = ...`. Use struct update syntax, `if`/`match`
  expressions, or fully populated builders.
- Take references (`&PaymentAttempt`, `impl AsRef<str>`) when you don't need ownership.
  - Clone the field you need (`attempt.field.clone()`), not the whole struct (`attempt.clone().field`).
  - Don't clone `Copy` types.
  - Don't clone large objects just to read one field later.
- Keep things where they are used. Connector-specific helpers and consts go in that connector's
  module, flow-specific consts go in the flow's module, and module-local items stay private. Don't
  push single-use items into `common_utils`/global `consts.rs`.
- Imports:
  - Put them at the top of the file (or of `mod tests`), never inside function bodies.
  - Import the parent module and refer to items through it (`use crate::core::api_locking;` then
    `api_locking::GetLockingInput`), not the item itself.
  - No wildcard imports.
  - Don't spell out `crate::...` paths inline when the module is already imported.
- Don't hardcode business values in code: card networks, intervals, versions, statuses, feature
  toggles, `FutureUsage::OffSession`, sandbox ids. Derive them from the request or response, or
  read them from config (TOML or superposition). Name unavoidable literals as consts with a
  comment explaining the value. Use raw string literals (`r#"..."#`) instead of escaped JSON.
- Keep lists alphabetical: connector lists in `connectors.rs`, `default_implementations*.rs`, the
  `Connector` enum, settings structs and config files, `Cargo.toml` dependencies, and
  required-fields entries. In `Cargo.toml`, put workspace crates in the first-party block.
- Wrap large futures with `Box::pin` (`clippy::large_futures`). Don't wrap a whole function body in
  `async move {}` when the function can just be `async`.

## Control flow and idioms

- Prefer `match` to `if`/`else if` ladders and nested `if`s, and match on tuples to flatten
  combinations. Combine arms with the same result using `|`, and use `matches!` for boolean checks.
- No `_ =>` wildcard arms on enums we own or map from connectors. List every variant so a new
  variant forces a decision. When a catch-all is truly right, log the unexpected value.
- Use `if let Some(x)` (or combinators like `map`/`and_then`/`ok_or`/`zip`) instead of `is_some()`
  followed by `unwrap`. But don't build long chains that hide the logic.
- Use early `return` only to short-circuit errors (prefer `?`), not to return success values from
  the middle of branchy code.
- If a `match` on connector or flow name keeps growing, make it a method on the relevant trait (for
  example the connector specification trait).

## Naming and comments

- Follow the Rust API guidelines:
  - Treat acronyms as words: `KmsValue`, `SdkInformation`, not `KMSValue`, `SDKInformation`.
  - Use snake_case module aliases.
  - Don't rename fields to non-snake_case. Use `#[serde(rename_all = "...")]` at struct level, and
    `#[serde(rename = "...")]` only for exceptions.
- A name must describe everything the item does. If a function stores CVC *and* holder name, don't
  call it `store_cvc_*`. Avoid `res`, `data`, `dc`, `helper`, `*_v2` and similar. Name futures
  `*_fut`, and use plurals for collections. Match the naming of sibling types (`*Request`,
  `*Response`, `*QueryParams`, ...).
- Don't put a connector's name into generic code, configs or test names.
- Spelling is checked by `typos`. For legitimate domain words, add the word to `.typos.toml`
  `[default.extend-words]` instead of allow-listing each identifier.
- Comment the *why* of non-obvious code: unusual match arms, magic values, workarounds, deliberate
  deviations. No noise comments. Doc comments describe what the item is, with units (`seconds`,
  `milliseconds`) and accurate grammar. Give cryptic connector codes full variant names plus
  `#[serde(rename = "...")]`.
- A `TODO` must say what is left and why, ideally with an issue number: `// TODO(#1234): ...`.

## Backward compatibility and staggered deployments

Old and new application versions run against the same database and Redis during a deployment, and
merchants integrate against the public API.

- Don't make breaking API changes. That includes:
  - renaming fields or changing their casing
  - making optional request fields required
  - removing or reshaping response fields
  - starting to ignore an input that used to be honoured (headers included)

  Add new optional fields instead.
- Changing the shape of a type stored as JSON (in a JSONB column or Redis) must still deserialize
  old rows.
- When you introduce a new stored field, the first PR only *writes* it. Reading it in logic or
  matching on it comes in a follow-up after one deployment cycle, because existing rows won't have
  it.
- When moving data to a new column, keep writing both until reads have switched over. Stop writing
  the old one only after that.

## Database and migrations

- Put migrations in the right tree: `migrations/` (v1), `v2_compatible_migrations/`, or
  `v2_migrations/` (v2-only; `DROP COLUMN` is acceptable only there).
- Write idempotent SQL: `ADD COLUMN IF NOT EXISTS`, `DROP ... IF EXISTS`,
  `CREATE INDEX CONCURRENTLY IF NOT EXISTS`. Make `down.sql` undo `up.sql`. Combine multiple
  `ALTER TABLE` statements on the same table into one.
- New columns on existing tables are nullable. Don't add `NOT NULL DEFAULT ...` (apply the default
  in application code), `DEFAULT NULL`, or `DEFAULT NOW()` for values the application always sets.
- Never `RENAME COLUMN` or change a column type in place. Add a new column, dual-write, then migrate.
- New query filters need a supporting index (created/dropped `CONCURRENTLY`). Don't add indexes or
  query functions "for later".
- Keep `schema.rs` / `schema_v2.rs` in sync with the migrations.
- `diesel_models` must not depend on `api_models`. `*Update` enums live in domain models, and diesel
  has `*UpdateInternal`. In diesel update structs, `None` means "leave this column unchanged".
- Ids that are globally unique (v2 ids, etc.) are queried by id alone. Check ownership after the
  fetch instead of adding `merchant_id` to every query.
- In KV-enabled flows, set `updated_by` to `storage_scheme.to_string()`. KV routing depends on it.
- When you update a cached entity or config, invalidate the cache
  (`redact_from_redis_and_publish`).
- Respect service boundaries: payment-methods, revenue-recovery and subscription code must not read
  payment tables directly.
- Drop DB calls whose result is unused.

## Configuration

- When you add a config key, add it everywhere it is needed:
  - `config/development.toml`, `config/docker_compose.toml`, and `config/config.example.toml`
    (with a comment explaining the key and the expected value).
  - Then **either** `config/deployments/env_specific.toml` (values that differ per environment or
    are secrets) **or** `config/deployments/{integration_test,sandbox,production}.toml`. Never
    both.
  - Also `loadtest/config/development.toml` where relevant.
- Connector metadata and auth fields go in `crates/connector_configs/toml/{development,sandbox,production}.toml`.
- New fields in settings structs need `#[serde(default)]` (on the field or the struct, plus a
  `Default` impl). Self-hosted users upgrade the binary with their old config file, and a missing
  required key fails startup.
- Secrets in config are `Secret<String>` and decrypted at startup via `SecretsHandler`.
- Features that need an external service are disabled by default in `development.toml`.
- Never put test or sandbox URLs in `production.toml`. Keep `base_url` styles (trailing slash)
  consistent across files.
- Put keys under the relevant existing section. Remove keys the code doesn't read, from every file.
- Don't re-validate values that the config builder already validated.

## v1 / v2 feature flags

- Gate with `#[cfg(feature = "v1")]` / `#[cfg(feature = "v2")]` only when behaviour actually
  differs. Version-agnostic code (merchant-level routes, new modules with no v2 counterpart) needs
  no flag. Write `feature = "v2"`, not `not(feature = "v1")`.
- Prefer separate v1 and v2 functions over many inline `cfg` blocks inside one function. Merge
  identical `cfg`-gated import blocks.
- When changing one version's code path, check the other version's counterpart. v1 helpers (for
  example webhook URL builders) are often wrong for v2.
- Don't leave unused v2 stubs or parameters behind, and add `olap` to the gate for olap-only code.

## Tests

- `unwrap`/`expect` are acceptable only in tests, never in `MockDb` or other `src` code. Implement
  `MockDb` methods instead of returning `MockDbError`, because integration tests depend on them.
- Put tests for large files in a separate file. Test-only dependencies go in `[dev-dependencies]`.
  Don't add placeholder test modules.
- Cover the scenarios the change introduces (each combination of old and new inputs), and include
  the results in the PR description.

## Self-review checklist

Before requesting review, walk the diff and check:

1. Every internal error has an accurate `attach_printable`, and no error is silently dropped.
2. Every sensitive field is `Secret`, and nothing unmasked is logged.
3. No new `String`/`i64`/`Value` where an id type, enum, `MinorUnit` or struct exists.
4. No new helper duplicates an existing one, and logic lives in an `impl` or `From` where it belongs.
5. No unnecessary `clone`, `mut`, `Option`, `_ =>` arm, hardcoded value or full-path inline import.
6. Config keys, migrations, OpenAPI and `schema.rs` are updated everywhere they need to be.
7. Old rows and old app versions keep working (staggered deployment).
8. No unrelated changes, debug leftovers, commented-out code or stale TODOs.
9. `just fmt` and `just clippy` (plus `just clippy_v2` if relevant) pass.
