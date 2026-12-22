#!/usr/bin/env bash
# Lynq+ entrypoint: maps the platform's PG*/REDIS variables onto ROUTER__* and starts one role.
#   entrypoint.sh            start $LYNQ_ROLE (router | scheduler)
#   entrypoint.sh migrate    apply pending migrations + required config rows, then exit
#                            (Railway: pre-deploy command of the router service only)
set -euo pipefail

fail() { echo "[lynq] $*" >&2; exit 1; }
need() { local v; for v in "$@"; do [[ -n "${!v:-}" ]] || fail "required variable $v is not set"; done; }

need PGHOST PGUSER PGPASSWORD PGDATABASE
export PGPORT="${PGPORT:-5432}"

migrate() {
  # diesel wants a URL; percent-encode the credentials so any password works.
  enc() { local s="$1" o="" c i; for ((i = 0; i < ${#s}; i++)); do c="${s:i:1}"
    case "$c" in [a-zA-Z0-9.~_-]) o+="$c" ;; *) o+=$(printf '%%%02X' "'$c") ;; esac; done; printf '%s' "$o"; }
  DATABASE_URL="postgresql://$(enc "$PGUSER"):$(enc "$PGPASSWORD")@${PGHOST}:${PGPORT}/$(enc "$PGDATABASE")"
  export DATABASE_URL
  local cfg; cfg=$(mktemp --suffix=.toml)   # no print_schema: the image has no source tree
  echo "[lynq] applying migrations"
  diesel --config-file "$cfg" migration run --migration-dir /local/migrations
  # The router refuses to start when `payment_callback` is missing. Never overwrite an operator's value.
  psql -v ON_ERROR_STOP=1 -qc \
    "INSERT INTO configs (key, config) VALUES ('payment_callback', '{\"mode\":\"legacy\"}') ON CONFLICT (key) DO NOTHING;"
  echo "[lynq] database ready"
}

if [[ "${1:-}" == "migrate" ]]; then migrate; exit 0; fi

for db in MASTER_DATABASE REPLICA_DATABASE ACCOUNTS_DATABASE GLOBAL_DATABASE ANALYTICS__SQLX; do
  export "ROUTER__${db}__HOST=${PGHOST}" "ROUTER__${db}__PORT=${PGPORT}" \
         "ROUTER__${db}__USERNAME=${PGUSER}" "ROUTER__${db}__PASSWORD=${PGPASSWORD}" \
         "ROUTER__${db}__DBNAME=${PGDATABASE}"
done

# docker_compose.toml carries PUBLIC development secrets: refuse to run on them.
need ROUTER__REDIS__HOST ROUTER__SECRETS__ADMIN_API_KEY ROUTER__SECRETS__JWT_SECRET \
     ROUTER__SECRETS__MASTER_ENC_KEY ROUTER__API_KEYS__HASH_KEY ROUTER__USER_AUTH_METHODS__ENCRYPTION_KEY
[[ "$ROUTER__SECRETS__ADMIN_API_KEY" != "test_admin" ]] || fail "ROUTER__SECRETS__ADMIN_API_KEY is the public default"
[[ "$ROUTER__SECRETS__MASTER_ENC_KEY" =~ ^[0-9a-fA-F]{64}$ ]] || fail "ROUTER__SECRETS__MASTER_ENC_KEY must be 64 hex characters"

export ROUTER__SUPERPOSITION__BACKUP_FILE_PATH="${ROUTER__SUPERPOSITION__BACKUP_FILE_PATH:-/local/config/superposition_seed.toml}"
# Nothing to poll unless a real Superposition endpoint is configured; hourly keeps the log quiet.
export ROUTER__SUPERPOSITION__POLLING_INTERVAL_MILLISECONDS="${ROUTER__SUPERPOSITION__POLLING_INTERVAL_MILLISECONDS:-3600000}"
export ROUTER__LOG__CONSOLE__LEVEL="${ROUTER__LOG__CONSOLE__LEVEL:-INFO}"

CONFIG=/local/config/docker_compose.toml
case "${LYNQ_ROLE:-router}" in
  router) exec /local/bin/router -f "$CONFIG" ;;
  scheduler)
    # Producer and consumer are two small processes; one container is cheaper than two services.
    # If either stops, stop the other and exit non-zero so the platform restarts both.
    export ROUTER__SCHEDULER__SERVER__HOST=0.0.0.0
    SCHEDULER_FLOW=producer ROUTER__SCHEDULER__SERVER__PORT=3001 /local/bin/scheduler -f "$CONFIG" & pids=($!)
    SCHEDULER_FLOW=consumer ROUTER__SCHEDULER__SERVER__PORT="${PORT:-3000}" /local/bin/scheduler -f "$CONFIG" & pids+=($!)
    trap 'kill -TERM "${pids[@]}" 2>/dev/null; wait; exit 0' TERM INT
    rc=0; wait -n || rc=$?
    kill -TERM "${pids[@]}" 2>/dev/null || true; wait || true
    fail "a scheduler process stopped (exit $rc)" ;;
  *) fail "unknown LYNQ_ROLE '${LYNQ_ROLE}'" ;;
esac
