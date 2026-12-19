#!/usr/bin/env bash
# Required-fields sync checks: native router and payment_methods tests, the ignored CLI
# orchestration tests, the real seed CLI on the committed profile, and the v1-only build guards.
# Uses no network services, Superposition, Docker or uploads. Runs unchanged in CI and locally.
#
# Fixture roots: RF_CLI_FIXTURE_ROOT and RF_SEED_FIXTURE_ROOT must not exist yet; this script
# registers them. If either is unset, it is created under a fresh `mktemp -d` directory.
# Python: "${PYTHON:-python3}", 3.11 or newer.
#
# There is no final `git diff --exit-code`: no step can write a tracked file. Cargo runs with
# `--locked`, the tests and scripts write only under the two fixture roots, and test_seed_cli.py
# itself asserts that `git status` and config/superposition_seed.toml are unchanged by the binary.
set -euo pipefail
cd "$(dirname "$0")/../.."

python="${PYTHON:-python3}"
target="${CARGO_TARGET_DIR:-target}"
router_test_features=required_fields_sync,email
pm_features=v1,required_fields_sync,storage_impl/default,hyperswitch_interfaces/v1

if [[ -z "${RF_CLI_FIXTURE_ROOT:-}" || -z "${RF_SEED_FIXTURE_ROOT:-}" ]]; then
  fresh="$(cd "$(mktemp -d)" && pwd -P)"
  RF_CLI_FIXTURE_ROOT="${RF_CLI_FIXTURE_ROOT:-$fresh/cli}"
  RF_SEED_FIXTURE_ROOT="${RF_SEED_FIXTURE_ROOT:-$fresh/seed}"
  echo "Fixture roots: RF_CLI_FIXTURE_ROOT=$RF_CLI_FIXTURE_ROOT RF_SEED_FIXTURE_ROOT=$RF_SEED_FIXTURE_ROOT"
fi

# Router lib tests need `email` (a pre-existing gap on main), so this build is not the attested one.
cargo test --locked -p router --features "$router_test_features" --lib -- required_fields_sync configs::cli
cargo test --locked -p payment_methods --features "$pm_features" --lib required_fields_renderer

"$python" scripts/required_fields_ci/register.py --root "$RF_CLI_FIXTURE_ROOT" --purpose 'Step 7 offline CLI checks'
"$python" scripts/required_fields_ci/register.py --root "$RF_SEED_FIXTURE_ROOT" --purpose 'Step 14 isolated seed and CI checks'
# The tests compare the marker's canonical root with the environment value.
RF_CLI_FIXTURE_ROOT="$(cd "$RF_CLI_FIXTURE_ROOT" && pwd -P)"
RF_SEED_FIXTURE_ROOT="$(cd "$RF_SEED_FIXTURE_ROOT" && pwd -P)"
export RF_CLI_FIXTURE_ROOT RF_SEED_FIXTURE_ROOT

# Ignored CLI safety tests (no mutation dispatch, refusals, redaction), then the CLI profiles.
cargo test --locked -p router --features "$router_test_features" --lib command_tests -- --ignored
cargo test --locked -p payment_methods --features "$pm_features" --lib export_router_cli_profiles -- --ignored

# The attested build: exactly the feature keys in config/required_fields_sync/local-seed-policy.json.
cargo build --locked -p router --features required_fields_sync --bin router
"$python" scripts/required_fields_ci/test_seed_cli.py --root "$RF_SEED_FIXTURE_ROOT" \
  --exported "$RF_CLI_FIXTURE_ROOT" --router "$target/debug/router"
"$python" scripts/required_fields_ci/check_build_guards.py --root "$RF_SEED_FIXTURE_ROOT"
