# Required-fields sync

Derives Superposition `dynamic_fields.*` configuration from the compiled Rust required-fields
rules, so the SDK's dynamic fields can come from one reviewed source instead of a hand-edited
seed. Design history and per-step evidence are kept outside the repository.

## 1. Purpose and status

- The code sits behind the router feature `required_fields_sync` (v1 only, off by default). Builds
  without the feature are unchanged. `build.rs` and `lib.rs` in both crates refuse the feature
  without `v1` or together with `v2`.
- **Works today:** the offline renderer, `required-fields render` and the offline
  `required-fields seed --check` / `--output` against `config/superposition_seed.toml`.
- **Refuses today, by design:** the committed profile (`config/required_fields_sync/`) has no
  approved mappings yet, so `seed --check` on it exits 2 with `mapping_unresolved`. The report's
  `diagnostic_counts` give the current numbers of `MissingBinding` and `MalformedOptions`.
- **Disabled:** every command that reads or writes a Superposition workspace. The production
  target registry is empty and hosted apply has no enabled variant (section 6).

## 2. Architecture

```text
payment_methods (pure, no I/O)                  router (feature required_fields_sync)
------------------------------                  ---------------------------------------------
RequiredFields + bank config                    seed            edit the local seed (offline)
  -> EffectiveInputs::capture                   inventory       complete read-only discovery
  -> render(profile: policy, catalog,           ownership       explicit adoption grants
            exclusions, release)                preflight       live prerequisites, schemas
  -> RenderedBundle (desired contexts,          plan, impact    candidate actions, SDK impact
     defaults, input manifest, hashes)          apply, mutation one-attempt writes (disabled)
                                                journal*        records written before dispatch
                                                coordination*   lease, owner, writer exclusion
                                                verification*   V1-V4 read-only checks
                                                recovery*       observe-first recovery, restore
                                                operation*,     CLI commands and their runtime
                                                command*
                                                attestation     startup observation, no authority
```

- **Renderer** (`crates/payment_methods/src/configs/required_fields_renderer*`): `vocabulary`
  maps compiled enums to SDK labels with no catch-all, `render` builds the desired bundle and
  refuses as a whole (never a partial bundle), `artifacts` holds the versioned contracts and
  canonical hashes.
- **Router module** (`crates/router/src/core/required_fields_sync*`): everything after the bundle.
  `verified_desired` re-runs the renderer before the planner sees a bundle, so a caller cannot
  supply a different desired map under a matching hash.
- **CLI** (`crates/router/src/configs/cli.rs`, `src/bin/router.rs`): `router required-fields …`
  dispatches before `AppState`, database, Redis or secret initialization.
- **Build identity:** `build.rs` exports `REQUIRED_FIELDS_FEATURE_KEYS` (the enabled Cargo
  features). The renderer records them in the input manifest, and the seed policy pins the exact
  set (`router_feature_keys`, `payment_methods_feature_keys`). A binary built with other features
  is refused.

## 3. Commands

Every command prints one JSON report. A refusal exits non-zero: 2 for invalid input or a refused
contract, 3 when the target is not authoritative or does not match. Reports always state
`superposition_mutations_dispatched`, `leases_acquired` and `hosted_apply: disabled`.

| Command | What it does | What it refuses |
|---|---|---|
| `render --input-profile P --output O` | Renders compiled rules with profile P | unresolved mappings, malformed options, existing output |
| `seed --input-profile P --seed-policy S --template T --check` | Compares the generated seed with T in memory | drift (`seed_drift`), unapproved scope, wrong build features |
| `seed … --output O` | Writes a new seed file (mode 0600) | an existing O; it never edits T |
| `plan --input-profile P --target ID --plan-config C --output O` | Read-only discovery and a provisional candidate | any target not in the registry (all of them today) |
| `status`, `apply`, `resume`, `restore` | Run evidence, guarded apply, replan after a run, inverse plan | disabled mode, unregistered or mismatched targets, before reading settings or credentials |

Shortcuts:

```sh
just required-fields-seed-check config/required_fields_sync/local-profile.json config/required_fields_sync/local-seed-policy.json
just required-fields-seed-generate <profile> <policy> <output>
```

Build flags:

- binary: `cargo build -p router --features required_fields_sync --bin router`;
- router lib tests also need `email` (`--features required_fields_sync,email`), a gap that also
  exists on `main`;
- `payment_methods` alone: `--features v1,required_fields_sync,storage_impl/default,hyperswitch_interfaces/v1`.

## 4. Inputs

- `config/required_fields_sync/local-profile.json`: the input profile for the local seed.
  `inputs.kind = "seed"` with the 27 EPS/Stripe banks from `config/development.toml`; `policy`
  (connector, payment method and type labels, source bindings), `catalog` (field metadata) and
  `exclusions`.
- `config/required_fields_sync/local-seed-policy.json`: binds that profile by `profile_hash`,
  pins the build feature keys and holds the ownership `scope`. The scope is `refused` until the
  mapping, catalog and grants are reviewed.
- Every decision in a profile is `{ "status": "approved", "value": …, "review": … }` or a refusal.
  **Approvals are written by people, with a real review reference.** Nothing in this repository
  generates them.
- `release` (`application_revision`, `source_tree_hash`) is **declared, not verified, by Rust**.
  The current values were recorded before the branch was rebased; regenerate them when real
  approvals are written.
- `crates/payment_methods/src/configs/required_fields_renderer/sdk_v1_cases.json` is a test
  fixture: the SDK mapping cases the renderer tests compare against. Nothing embeds it in a binary.

## 5. Safety model

- **Explicit inputs only.** Profiles, policies, templates, targets and outputs are command
  arguments. The seed path ignores ambient `ROUTER__` settings; effective-settings profiles are
  bound to an expected settings hash.
- **Outputs** are created exclusively (never overwritten, never through a symlink), with mode 0600.
  Reports are redacted: no secrets, fixture roots or raw live rows on stdout.
- **Whole-bundle refusal.** Any unresolved mapping, duplicate producer or malformed option refuses
  the run; there is no partial output.
- **Registered targets only.** Targets are certified, allowlisted identities, never an endpoint,
  org or workspace given on the command line. The registry is empty.
- **Certified client.** Writes and reads use the Superposition SDK version the code was checked
  against (`CERTIFIED_SUPERPOSITION_CLIENT`, 0.120.1); other versions refuse. `mutation_wire_tests`
  and `sdk_wire_tests` freeze the serialized requests.
- **One attempt per mutation.** Requests are compiled to frozen bytes and sent at most once; an
  unknown outcome is observed, never retried blindly.
- **Journal before dispatch.** Each request is recorded durably before it is sent; recovery
  starts from the journal and a fresh inventory, never from executor memory.
- **Coordination.** An owner-checked lease and writer exclusion guard every apply, resume and
  restore.
- **Verification (V1-V4)** re-reads the persisted export, the SDK routes of every serving pod,
  the browser behaviour of those responses and the backup publication. A run is complete only
  when all of them pass.

## 6. What is disabled

- `HostedApply` has a single variant, `Disabled`.
- The production target registry is empty, so `plan`, `status`, `apply`, `resume` and `restore`
  refuse before reading settings or credentials.
- The Kubernetes coordination adapter refuses a registered target (`CertificationPending`); only
  its loopback test fixture exercises it.
- The seed uploader is never invoked.
- The verification reads have no production implementation. In particular the V3 browser
  receipt reader belongs with the hyperswitch-web verifier, so V3 fails closed and no run can be
  verified.

## 7. Open gates

- **Mapping approvals:** over 1,600 compiled sources have no approved binding, and a few source
  options are malformed (for example a single `DK,FI,NO,SE` value). Until they are reviewed,
  every real profile refuses.
- **Server contract certification** against a real Superposition server.
- **Read access to a real workspace** for a read-only inventory and plan.
- **Writer exclusion** for other writers of the delegated attributes during an apply.
- **Journal store and retention** for production recovery records.

## 8. Adding or changing a field

1. Change the rule in `crates/payment_methods/src/configs/payment_connector_required_fields.rs`.
2. Run the renderer tests. A new source shows up as `MissingBinding`; a changed option list
   shows up as a changed desired value.
3. Add a reviewed binding (`policy.bindings`) and, for a new field, a catalog entry to the
   profile, each approved with a review reference. To leave a source out, add an exclusion with
   its reason and review.
4. Update `profile_hash` and, if the grants change, `scope` in the seed policy.
5. `just required-fields-seed-generate <profile> <policy> <output>` and review the diff between
   the output and `config/superposition_seed.toml`.
6. Replace the seed with the reviewed output, then `just required-fields-seed-check …` must
   exit 0.
7. Open the pull request; the `Required-fields sync` workflow runs the checks in section 9.

## 9. Testing

Native tests:

```sh
cargo test -p router --features required_fields_sync,email --lib required_fields_sync
cargo test -p router --features required_fields_sync,email --lib configs::cli
cargo test -p router --features email --lib configs::cli   # feature off; local only
cargo test -p payment_methods --features v1,required_fields_sync,storage_impl/default,hyperswitch_interfaces/v1 --lib required_fields_renderer
```

`scripts/required_fields_ci/offline_checks.sh` is what CI runs (`.github/workflows/required-fields.yml`,
path-filtered). It runs the native tests, the ignored CLI tests, the real seed CLI
(`test_seed_cli.py`, 12 cases, including the committed profile's expected refusal) and the
v1-only build guards. It needs no network services. Locally it creates its own fixture roots
under `mktemp -d`; set `PYTHON` if `python3` is older than 3.11.

**Ignored tests.** They write only inside a registered fixture root: an absolute, canonical,
new directory holding an `owner.json` marker:

```json
{"owner": "<uuid4>", "purpose": "<purpose>", "root": "<root>", "cleanup_scope": "<root>", "hosted_target": null}
```

`scripts/required_fields_ci/register.py --root <root> --purpose <purpose>` writes it for the
Step 7 and Step 14 purposes; for the others, write the same JSON by hand. Then run
`cargo test … --lib <test> -- --exact --ignored` with the variable set.

| Test (under `core::required_fields_sync::` unless noted) | Variable | `purpose` | Notes |
|---|---|---|---|
| `payment_methods` `configs::required_fields_renderer::render_tests::export_router_cli_profiles` | `RF_CLI_FIXTURE_ROOT` | `Step 7 offline CLI checks` | Writes `seed-profile.json`, `effective-profile.json`, `blocked-profile.json` (create-new, so once per root) |
| `tests::required_fields_inputs_settings_precedence` | `RF_FOUNDATION_FIXTURE_ROOT` | any (only `owner.json` must exist) | Re-runs itself twice in child processes with a cleared environment |
| `plan::tests::command_tests::cli_orchestration_never_dispatches_mutations_or_exports_live_values` | `RF_CLI_FIXTURE_ROOT` | `Step 7 offline CLI checks` | Own child directory per test |
| `plan::tests::command_tests::cli_disabled_unregistered_and_mismatched_targets_refuse_before_settings_or_credentials` | `RF_CLI_FIXTURE_ROOT` | `Step 7 offline CLI checks` |  |
| `plan::tests::command_tests::cli_invalid_inputs_output_collisions_and_renderer_refusals_are_redacted` | `RF_CLI_FIXTURE_ROOT` | `Step 7 offline CLI checks` |  |
| `plan::tests::command_tests::cli_discovery_failure_cannot_become_a_successful_empty_plan` | `RF_CLI_FIXTURE_ROOT` | `Step 7 offline CLI checks` |  |
| `journal::tests::fixture::independent_process_recovery_and_filesystem_tamper` | `RF_JOURNAL_FIXTURE_ROOT` | `Step 8 isolated journal checks` | Starts `independent_reader_child` in a child process (name now derived from `module_path!()`) |
| `journal::tests::fixture::independent_reader_child` | set by its parent (`RF_JOURNAL_CHILD_STORE`) | same root | Helper; run only by the test above |
| `kubernetes_coordination::tests::owned_loopback_adapter_cas_conflict_unknown_outcome_and_restart` | `RF_COORDINATION_FIXTURE_ROOT` | `Step 9 isolated coordination checks` | Needs `python3`; starts `kubernetes_coordination_fixture.py` on `127.0.0.1` (path repointed) |
| `plan::tests::verification_tests::verification_actual_provider_startup_and_last_good_are_separate` | `RF_VERIFICATION_FIXTURE_ROOT` | `Step 11 isolated verification checks` | Files only |
| `verification_http::tests::bounded_registered_reads_reject_partial_redirect_encoded_and_malformed_responses` | `RF_VERIFICATION_FIXTURE_ROOT` | `Step 11 isolated verification checks` | Binds its own `127.0.0.1` listener |
| `plan::tests::apply_tests::recovery_tests::fixture::independent_recovery_after_executor_disappears` | `RF_RECOVERY_FIXTURE_ROOT` | `Step 12 isolated recovery checks` | Starts `independent_reader_child` in a child process (name now derived from `module_path!()`) |
| `plan::tests::apply_tests::recovery_tests::fixture::independent_reader_child` | set by its parent (`RF_RECOVERY_CHILD`) | same root | Helper; run only by the test above |
| `plan::tests::apply_tests::operation_tests::operation_file_contract_and_exported_binary_inputs` | `RF_OPERATION_FIXTURE_ROOT` | `Step 13 isolated command checks` |  |
| `command_runtime::attestation_tests::startup_desired_observation_uses_loaded_settings_and_refuses_seed_or_hash_drift` | `RF_OPERATION_FIXTURE_ROOT` | `Step 13 isolated command checks` | Needs `seed-profile.json` from `export_router_cli_profiles` copied into the root |

None of them contacts a network service. The two loopback tests bind only `127.0.0.1` listeners
they start themselves.

## 10. Follow-ups

- Mapping approvals for the committed profile, written by a reviewer.
- Server contract certification.
- The browser receipt reader (V3), together with the hyperswitch-web verifier.
- A read-only inventory and plan against an integration workspace.
