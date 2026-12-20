#!/bin/sh
# Run the router built from the current checkout (../target/debug/router) on the host, against the
# POC Postgres and Redis containers. It listens on 127.0.0.1:8091 and logs to main/router.log.
# Uses the repository's config/development.toml with only hosts, ports and database names overridden.
cd "$(dirname "$0")/../.."
for db in MASTER REPLICA ACCOUNTS GLOBAL; do
  export ROUTER__${db}_DATABASE__HOST=127.0.0.1 ROUTER__${db}_DATABASE__PORT=55440 ROUTER__${db}_DATABASE__DBNAME=hyperswitch_main
done
# Analytics has its own connection settings; without this it would use localhost:5432.
export ROUTER__ANALYTICS__SQLX__HOST=127.0.0.1 ROUTER__ANALYTICS__SQLX__PORT=55440 ROUTER__ANALYTICS__SQLX__DBNAME=hyperswitch_main
export ROUTER__REDIS__HOST=127.0.0.1 ROUTER__REDIS__PORT=56379
export ROUTER__SERVER__HOST=127.0.0.1 ROUTER__SERVER__PORT=8091
export ROUTER__SUPERPOSITION__ENDPOINT=http://127.0.0.1:58081   # seeded by scripts/seed_superposition.sh
# The built-in dummy connector calls back into the router. development.toml assumes port 8080,
# and the router only serves those routes to requests addressed to "localhost".
export ROUTER__CONNECTORS__DUMMYCONNECTOR__BASE_URL=http://localhost:8091/dummy-connector
export RUST_MIN_STACK=33554432   # the unoptimised build overflows the default thread stack
exec ./target/debug/router -f config/development.toml > mongo-fdw-poc/main/router.log 2>&1
