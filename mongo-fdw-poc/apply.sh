#!/bin/sh
# Generate and apply the MongoDB-backed replacement for each table named, then move the
# table's existing rows into MongoDB through the new view. The original table is kept,
# renamed to <table>_pg, as a reference.
# PGDATABASE picks the database (see psql.sh).
cd "$(dirname "$0")"
failed=""
for t in "$@"; do
  ./generate.py "$t" || { failed="$failed $t"; continue; }
  ./psql.sh -f "out/$t.sql" >/dev/null 2>&1 || { ./psql.sh -f "out/$t.sql" 2>&1 | tail -2; failed="$failed $t"; continue; }
  docker exec -i mongo-fdw-poc-mongo-1 mongosh --quiet < "out/$t.mongo.js" >/dev/null
  moved=$(./psql.sh -Atc "WITH m AS (INSERT INTO public.\"$t\" SELECT * FROM public.\"${t}_pg\" p WHERE NOT EXISTS (SELECT 1 FROM public.\"$t\") RETURNING 1) SELECT count(*) FROM m")
  echo "applied $t (moved $moved existing rows into MongoDB)"
done
[ -z "$failed" ] || { echo "FAILED:$failed"; exit 1; }
