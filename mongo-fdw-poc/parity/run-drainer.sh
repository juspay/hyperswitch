#!/bin/sh
# Run one drainer from the current-main build: it reads the queued SQL from Redis and replays it into the database.
# Usage: parity/run-drainer.sh <name> <database> <redis_port> <health_port>     logs to parity/drainer-<name>.log
name="$1"; db="$2"; redis="$3"; port="${4:-8000}"
cd "$(dirname "$0")/../.."
export DRAINER__MASTER_DATABASE__HOST=127.0.0.1 DRAINER__MASTER_DATABASE__PORT=55440 DRAINER__MASTER_DATABASE__DBNAME="$db"
export DRAINER__SERVER__HOST=127.0.0.1 DRAINER__SERVER__PORT="$port"   # each drainer needs its own health-check port
export DRAINER__REDIS__HOST=127.0.0.1 DRAINER__REDIS__PORT="$redis"
exec ./target/debug/drainer -f config/development.toml > "mongo-fdw-poc/parity/drainer-$name.log" 2>&1
