#!/bin/sh
# Run the whole proof of concept from a clean state. Removes the POC containers and their data first.
set -e
cd "$(dirname "$0")"
ROUTER_COMMIT=233117e   # the commit the local router image (v1.123.1) was built from
wait_pg()     { until PGDATABASE=postgres ./psql.sh -c "select 1" >/dev/null 2>&1; do sleep 1; done; }
wait_router() { until curl -sf http://127.0.0.1:8090/health >/dev/null 2>&1; do sleep 1; done; }

docker compose --profile app down -v >/dev/null 2>&1 || true
# Migrations and config matching the router image, taken from git without touching the working tree.
if [ ! -d app/migrations ]; then
  mkdir -p app && (cd .. && git archive "$ROUTER_COMMIT" migrations config/docker_compose.toml) | tar -x -C app
fi
docker compose up -d --build >/dev/null 2>&1
wait_pg; sleep 3; wait_pg     # the Postgres image restarts once while it initialises
PGDATABASE=postgres ./psql.sh -c "ALTER SYSTEM SET log_line_prefix = '%m [%p] db=%d '" -c "SELECT pg_reload_conf()" >/dev/null

echo "== 1. One-table comparison on the current repository schema"
./init-db.sh hyperswitch_db ../migrations
PGDATABASE=hyperswitch_db ./apply.sh payment_intent
PGDATABASE=hyperswitch_db ./tests/run.sh payment_intent

echo "== 2. Payment flow on plain Postgres, with the router image and its own schema"
./init-db.sh hyperswitch_app app/migrations
docker compose --profile app up -d >/dev/null 2>&1
wait_router
start=$(date -u +%Y-%m-%dT%H:%M:%SZ)
./flow.sh baseline
sleep 1
docker logs --since "$start" mongo-fdw-poc-pg-1 2>&1 | grep "db=hyperswitch_app" | grep -E "execute |statement: " > app/baseline-statements.log
./app/tables-used.py app/baseline-statements.log app/tables-used.txt

echo "== 3. Convert every table that flow touched, then run the same flow with the data in MongoDB"
PGDATABASE=hyperswitch_app ./apply.sh $(cat app/tables-used.txt)
docker compose --profile app restart router >/dev/null 2>&1   # drop the router's cached statements
sleep 2; wait_router
./flow.sh mongo
