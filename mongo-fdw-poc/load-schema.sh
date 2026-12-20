#!/bin/sh
# Apply the Hyperswitch v1 migrations to the POC Postgres, in order, as ordinary tables.
# MIGRATIONS_DIR picks the migrations (default: the repository's current ones).
# This is the baseline the generator reads from. It does not touch the repository's schema.rs.
set -e
cd "$(dirname "$0")"
if ./psql.sh -Atc "select 1 from pg_class where relname in ('merchant_account', 'merchant_account_pg') limit 1" | grep -q 1; then
  echo "schema already loaded"; exit 0
fi
n=0
for d in "${MIGRATIONS_DIR:-../migrations}"/*/; do
  f="${d}up.sql"
  [ -f "$f" ] || continue
  ./psql.sh -f "$f" >/dev/null 2>>load-schema.err || { echo "FAILED: $f"; tail -5 load-schema.err; exit 1; }
  n=$((n+1))
done
echo "applied $n migrations"
