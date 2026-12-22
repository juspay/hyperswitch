#!/usr/bin/env bash
# Prints the MongoDB runtime schema for a Postgres database that has every migration applied.
#   scripts/mongo/gen_runtime_schema.sh postgres://user:pass@host:port/db > crates/diesel_models/src/mongo/schema_v1.json
# Set PSQL to run psql some other way, e.g. PSQL="docker exec -i my-pg psql -U postgres -d hs".
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
if [ -n "${PSQL:-}" ]; then
    ${PSQL} -X -q -At -v ON_ERROR_STOP=1 < "${here}/runtime_schema.sql"
else
    psql "${1:?database url}" -X -q -At -v ON_ERROR_STOP=1 < "${here}/runtime_schema.sql"
fi
