#!/bin/sh
# Run one router from the current-main build for the parity comparison.
# Usage: parity/run-router.sh <name> <port> <database> <redis_port>     logs to parity/router-<name>.log
# ROUTER_BIN picks another build, e.g. mongo-fdw-poc/target-v2/debug/router for the v2 API.
name="$1"; port="$2"; db="$3"; redis="$4"
cd "$(dirname "$0")/../.."
for d in MASTER REPLICA ACCOUNTS GLOBAL; do
  export ROUTER__${d}_DATABASE__HOST=127.0.0.1 ROUTER__${d}_DATABASE__PORT=55440 ROUTER__${d}_DATABASE__DBNAME="$db"
done
# Analytics has its own connection settings; without this it would use localhost:5432.
export ROUTER__ANALYTICS__SQLX__HOST=127.0.0.1 ROUTER__ANALYTICS__SQLX__PORT=55440 ROUTER__ANALYTICS__SQLX__DBNAME="$db"
export ROUTER__REDIS__HOST=127.0.0.1 ROUTER__REDIS__PORT="$redis"
export ROUTER__SERVER__HOST=127.0.0.1 ROUTER__SERVER__PORT="$port" ROUTER__SERVER__WORKERS=4
export ROUTER__SUPERPOSITION__ENDPOINT=http://127.0.0.1:58081
# The dummy connector calls back into the same router, and those routes answer only to "localhost".
export ROUTER__CONNECTORS__DUMMYCONNECTOR__BASE_URL="http://localhost:$port/dummy-connector"
# Redirect URLs the router hands out (3DS, wallets) must come back to this router, not to port 8080.
export ROUTER__MULTITENANCY__TENANTS__PUBLIC__BASE_URL="http://localhost:$port"
export RUST_MIN_STACK=33554432
exec "${ROUTER_BIN:-./target/debug/router}" -f config/development.toml > "mongo-fdw-poc/parity/router-$name.log" 2>&1
