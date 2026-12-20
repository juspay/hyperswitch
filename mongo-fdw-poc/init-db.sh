#!/bin/sh
# Create a database in the POC Postgres, load a set of migrations into it as ordinary tables,
# and set up mongo_fdw there.
# Usage: ./init-db.sh <database> <migrations_dir>
set -e
cd "$(dirname "$0")"
db="$1"; dir="$2"
PGDATABASE=postgres ./psql.sh -Atc "SELECT 1 FROM pg_database WHERE datname = '$db'" | grep -q 1 \
  || PGDATABASE=postgres ./psql.sh -c "CREATE DATABASE \"$db\""
PGDATABASE="$db" MIGRATIONS_DIR="$dir" ./load-schema.sh
# Aggregate pushdown is off because mongo_fdw returns no row, instead of 0, for a count that matches nothing.
PGDATABASE="$db" ./psql.sh \
  -c "CREATE EXTENSION IF NOT EXISTS mongo_fdw" \
  -c "CREATE SERVER IF NOT EXISTS mongo_server FOREIGN DATA WRAPPER mongo_fdw OPTIONS (address 'mongo', port '27017')" \
  -c "CREATE USER MAPPING IF NOT EXISTS FOR db_user SERVER mongo_server" \
  -c "ALTER DATABASE \"$db\" SET mongo_fdw.enable_aggregate_pushdown = false"
echo "database $db ready"
