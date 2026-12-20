#!/bin/sh
# Run a test file against the MongoDB-backed view and the reference Postgres table, then diff the output.
# Usage: tests/run.sh payment_intent
cd "$(dirname "$0")/.."
t="$1"
./psql.sh -v T="$t"      -f "tests/$t.sql" > "tests/$t.mongo.out" 2>&1
./psql.sh -v T="${t}_pg" -f "tests/$t.sql" > "tests/$t.pg.out" 2>&1
# The only expected difference is the relation name inside messages.
sed "s/${t}_pg/${t}/g" "tests/$t.pg.out" > "tests/$t.pg.norm"
if diff "tests/$t.pg.norm" "tests/$t.mongo.out" > "tests/$t.diff"; then
  echo "IDENTICAL: $(grep -c '^==' "tests/$t.mongo.out") test groups, $(wc -l < "tests/$t.mongo.out" | tr -d ' ') output lines"
else
  echo "DIFFERENT: see tests/$t.diff"; head -60 "tests/$t.diff"
fi
