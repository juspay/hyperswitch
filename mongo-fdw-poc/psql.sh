#!/bin/sh
# Run psql against the POC Postgres. Extra arguments are passed through.
# PGDATABASE picks the database: hyperswitch_db (default, current schema, used by the one-table spike)
# or hyperswitch_app (schema of the router image, used by the end-to-end run).
PGPASSWORD=db_pass exec psql -h 127.0.0.1 -p 55440 -U db_user -d "${PGDATABASE:-hyperswitch_db}" -v ON_ERROR_STOP=1 -X -q "$@"
