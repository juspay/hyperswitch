#!/bin/sh
# Two concurrency checks that plain Postgres passes by locking rows, run on both databases.
#
#  claim    N sessions each try to claim one row with a conditional update:
#             UPDATE ... SET config = 'taken' WHERE key = ... AND config = 'new' RETURNING key
#           Exactly one should succeed. The scheduler picks up tasks this way.
#  counter  N sessions each add 1 to a number stored in a row. The final value should be N.
#
# Usage: tests/race.sh [sessions] [rounds]
cd "$(dirname "$0")/.."
N="${1:-20}"; ROUNDS="${2:-10}"
for db in parity_pg parity_mongo; do
  wins=0; multi=0; lost=0
  for r in $(seq 1 "$ROUNDS"); do
    PGDATABASE=$db ./psql.sh -c "DELETE FROM configs WHERE key IN ('race_claim', 'race_counter'); INSERT INTO configs (key, config) VALUES ('race_claim', 'new'), ('race_counter', '0');"
    got=$(seq 1 "$N" | xargs -P "$N" -I{} sh -c "PGDATABASE=$db ./psql.sh -Atc \"UPDATE configs SET config = 'taken' WHERE key = 'race_claim' AND config = 'new' RETURNING key\" 2>/dev/null" | grep -c race_claim)
    wins=$((wins + got)); [ "$got" -gt 1 ] && multi=$((multi + 1))
    seq 1 "$N" | xargs -P "$N" -I{} sh -c "PGDATABASE=$db ./psql.sh -Atc \"UPDATE configs SET config = (config::int + 1)::text WHERE key = 'race_counter'\" >/dev/null 2>&1"
    final=$(PGDATABASE=$db ./psql.sh -Atc "SELECT config FROM configs WHERE key = 'race_counter'")
    lost=$((lost + N - final))
  done
  PGDATABASE=$db ./psql.sh -c "DELETE FROM configs WHERE key IN ('race_claim', 'race_counter');"
  echo "$db: claim: $wins winners over $ROUNDS rounds (should be $ROUNDS), rounds with more than one winner: $multi | counter: $lost of $((N * ROUNDS)) increments lost"
done
