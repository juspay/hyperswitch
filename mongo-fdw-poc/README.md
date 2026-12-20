# Hyperswitch on MongoDB through mongo_fdw: proof of concept

Hyperswitch runs unchanged while the tables a payment touches are stored in MongoDB.
Postgres stays in front as the query engine; `mongo_fdw` (stock 5.6.0 package, no source changes)
reads and writes the documents. Everything runs in containers bound to localhost and does not touch
a local Postgres, Redis or MongoDB.

## How it works

Each converted table is replaced by three objects, produced by `generate.py` from the table's own
definition in the Postgres catalog:

1. `<table>_ft`: a foreign table backed by a MongoDB collection, using only types `mongo_fdw` handles.
2. `<table>`: a view with the original name and column types, casting back to enums, `jsonb`, arrays and timestamps.
3. INSTEAD OF triggers on the view that write to the foreign table and answer `RETURNING`.

The original table is kept, renamed to `<table>_pg`, as a reference. Tables that are not converted
stay ordinary Postgres tables.

## Result (20 December 2026)

The flow was run on two routers:

| Router | Schema | Tables converted | Runs passed with data in MongoDB |
| --- | --- | --- | --- |
| Image `hyperswitch-router:standalone`, v1.123.1 (release 2026.02.02.0-hotfix16-8) | That release's 435 migrations | 17 (13 written, 4 read only) | 10 of 10 |
| Built from current `main` (commit 033f180aea) | Current 575 migrations | 16 (13 written, 3 read only) | 9 of 9 |

- The flow is: merchant, API key, connector, payment, retrieve, refund, list, customer.
- API responses have the same fields as the same flow on plain Postgres. Values match too, in a
  comparison that skips fields whose names contain `id`, `key`, `time`, `_at` and similar.
- The rows are in MongoDB only; the `_pg` reference tables received none.
- Rows moved from Postgres into MongoDB read back identical through the view, on every table that held rows, for both routers.
- `tests/run.sh payment_intent` runs 14 groups of statements against the MongoDB-backed view and the
  real table on the current schema (88 columns), and the output is identical.
- 40 simultaneous inserts of one key: one stored, 39 rejected with error 23505.
- `run-all.sh` reproduces the one-table comparison and the image run from a clean state. The run on `main` is described below and was done by hand.

## Run it

```sh
./run-all.sh        # removes the POC containers and data, then runs everything below
```

The steps it runs, which also work one at a time:

```sh
docker compose up -d --build                    # Postgres 18 + mongo_fdw on :55440, MongoDB on :27040
./init-db.sh hyperswitch_db ../migrations       # current schema as ordinary tables, plus mongo_fdw setup
PGDATABASE=hyperswitch_db ./apply.sh payment_intent
PGDATABASE=hyperswitch_db ./tests/run.sh payment_intent

./init-db.sh hyperswitch_app app/migrations     # schema of the router image's release
docker compose --profile app up -d              # adds Redis and the router on :8090
./flow.sh baseline                              # payment flow on plain Postgres
./app/tables-used.py app/baseline-statements.log app/tables-used.txt
PGDATABASE=hyperswitch_app ./apply.sh $(cat app/tables-used.txt)
docker compose --profile app restart router     # drop the router's cached statements
./flow.sh mongo                                 # same flow, data in MongoDB
```

`app/migrations` and `app/config` come from `git archive 233117e`, the commit the router image was built from.
`psql.sh` opens the POC Postgres; `PGDATABASE` picks the database.

### The router built from current main

`main` needs three things the older release did not, none of them related to MongoDB: a Superposition
service at startup, a `payment_callback` row in `configs`, and the admin key in the `Authorization` header
(`flow.sh` sends both forms).

```sh
(cd .. && CARGO_PROFILE_DEV_DEBUG=0 cargo build -p router --bin router)        # about 13 minutes, 10 GB in ../target
docker compose --profile app --profile main up -d                               # adds Superposition on :58081
(cd .. && SUPERPOSITION_URL=http://127.0.0.1:58081 SEED_FILE=config/superposition_seed.toml ./scripts/seed_superposition.sh)
./init-db.sh hyperswitch_main ../migrations
PGDATABASE=hyperswitch_main ./psql.sh -f ../.github/data/payment_callback_config.sql   # before converting configs
./main/run-router.sh &                                                           # router on :8091, logs to main/router.log
export BASE=http://127.0.0.1:8091 CONFIG=../config/development.toml
./flow.sh main-baseline                                                          # plain Postgres
./app/tables-used.py main/baseline-statements.log main/tables-used.txt           # from the Postgres statement log
PGDATABASE=hyperswitch_main ./apply.sh $(cat main/tables-used.txt)
pkill -f target/debug/router; ./main/run-router.sh &                             # restart to drop cached statements
./flow.sh main-mongo
```

If the router was started once before the `payment_callback` row existed, delete the cached miss first:
`redis-cli -p 56379 del payment_callback`.

## What is stored in MongoDB

One document per row, one field per column. Strings, integers, booleans and binary are native.
Enums are strings. `jsonb`, `json` and array columns are native documents and arrays.
Timestamps are strings, not MongoDB dates. A bare JSON string, number or boolean is wrapped as `{"__scalar": value}`.

## What had to be handled

| Finding | Handling |
| --- | --- |
| `mongo_fdw` rejects `RETURNING` | The trigger writes without it and returns the row |
| Enum and `jsonb` columns are not supported | Stored as string and as native document; the view casts back |
| MongoDB dates keep milliseconds only | Timestamps are stored as text |
| A bare JSON string, number or boolean reads back as NULL | Wrapped as `{"__scalar": value}` |
| A count that matches nothing returns no row when pushed down | `mongo_fdw.enable_aggregate_pushdown` is off |
| A filter on `_id` is not pushed down | Triggers address rows by primary key |
| Two simultaneous updates to one row overwrote each other | The update trigger writes only the changed columns and returns the stored row |
| Two simultaneous inserts of one key both pass the trigger's check | MongoDB's unique index rejects the second; the trigger reports it as 23505 |
| Postgres cannot compare `json[]` values, which the update trigger did to find changed columns | The trigger compares their text form (found on `main`, which updates `merchant_connector_account`) |

## Not covered

- Rollback: a rolled-back write stays in MongoDB (confirmed).
- Row locking: two updates to the same column of one row at the same moment can still overwrite each other.
- Unique indexes other than the primary key are checked in the trigger only, which is not safe under concurrent inserts.
- NOT NULL is enforced on insert, not on update.
- Upserts that name a conflict target fail on a converted table (confirmed: the repository's own
  `payment_callback_config.sql` errors once `configs` is converted). Joins between converted tables are untested.
- Speed: filters on enum and timestamp columns, sorting and LIMIT run in Postgres after fetching the
  rows that match the pushed-down equality filters. Nothing was measured beyond a single lookup.
- Redis KV and the drainer, and analytics queries.
- Postgres is still required.

## Stop and remove

```sh
pkill -f target/debug/router                      # the router built from main, if it is running
docker compose --profile app --profile main down -v
```

## API parity across the v1 spec

`parity/harness.py` sends every operation in `api-reference/v1/openapi_spec_v1.json` to two routers built from
the same commit of `main`, in step: one on plain Postgres (`parity_pg`), one with all 50 tables stored in
MongoDB (`parity_mongo`). It compares status, response body and the SQL each router sent.

Result on 20 December 2026, 158 operations, 169 requests:

| Result | Operations |
| --- | ---: |
| Works, same response on both | 93 |
| Same error on both, after reaching the database | 40 |
| Same error on both, before the database | 12 |
| Not served by this build | 13 |
| Different between the two | 0 |

Both routers sent identical statement lists for every request (418 statements, 114 distinct shapes, 33 tables),
the MongoDB side logged no database error, and every table ended with the same row count on both sides.
Two lists differ in order; that order is random between identical calls on plain Postgres too.
[parity/REPORT.md](parity/REPORT.md) has the result for each operation.

```sh
docker compose --profile app --profile main --profile parity up -d
for db in parity_pg parity_mongo; do
  ./init-db.sh $db ../migrations
  PGDATABASE=$db ./psql.sh -f ../.github/data/payment_callback_config.sql
done
PGDATABASE=parity_mongo ./apply.sh $(PGDATABASE=parity_mongo ./psql.sh -Atc "select relname from pg_class c join pg_namespace n on n.oid = c.relnamespace where n.nspname = 'public' and c.relkind = 'r'")
./parity/run-router.sh pg    8093 parity_pg    56381 &
./parity/run-router.sh mongo 8094 parity_mongo 56382 &
./parity/harness.py && ./parity/report.py
```

Limits: 52 of the operations return the same error on both sides (missing data, services or connectors that are
not set up locally), which shows parity but not that the feature works. Joins ran only on empty tables, no API
call issued an upsert, and 17 tables were never touched. The v2 spec was not run.

## Second round: features, every table, KV, analytics

These cover what the spec-wide run could only reach as errors. Both parity routers must be running.

| Script | What it does | Result |
| --- | --- | --- |
| `tests/all_tables.py parity_pg parity_mongo` | Generated insert, read, update, delete and duplicate insert on every table, diffed | 50 of 50 identical |
| `parity/features.py` | Declined card, 3DS and wallet redirects, cancel, refunds, payouts, seeded disputes and mandates, dashboard lists with joins | 57 requests, no difference |
| `parity/analytics.py` | 12 payment, refund and dispute analytics queries | Same rows on both |
| `parity/kv.py flow`, start drainers, `parity/kv.py check` | Payment and refund under Redis KV, then drained | Same rows on both, in MongoDB on that side |

Notes for running them:

- Payouts are off by default in Superposition. Turn them on with a PUT to `/default-config/payouts.should_allow_payouts` (value `true`), then restart the routers.
- Disputes and mandates cannot be produced by the dummy connector. `features.py` seeds those rows by SQL on both sides and reads them through the API; such steps are tagged "seeded".
- The drainer has to be built together with the router so their features match: `cargo build -p router -p drainer --bin router --bin drainer --features drainer/v1`. Start one per side with `parity/run-drainer.sh <name> <database> <redis_port> <health_port>`.
- `parity/report.py <file>.json -v` prints the verdict for each request of any of these runs.

## Latency

`parity/apiload.py 400 16` measures API latency under concurrent load on both routers. `tests/scale.py seed <rows>`
then `tests/scale.py time` loads the same generated payments on both sides and times the router's own statements.

- Through the API on small tables the two are level: median 15 ms on Postgres, 16 ms on MongoDB, about 0.7 ms extra per SQL statement. Under 16 concurrent requests, medians and throughput are within about 15% of each other.
- By key (lookup, insert, update): 0.4 to 1.1 ms on MongoDB at 1,000, 10,000 and 100,000 rows, against 0.2 to 1.3 ms on Postgres.
- Across a merchant's rows at 100,000 payments: newest 20 takes 705 ms against 23 ms, the join list 1,111 ms against 30 ms, count by status 453 ms against 9 ms. MongoDB returns every matching document and Postgres sorts or counts them.
- One MongoDB index on `(processor_merchant_id, customer_id)` took the customer list at 100,000 rows from 103 ms to 2 ms.

The routers are unoptimised builds, so compare the two sides, not the absolute numbers.

## The v2 API

v2 is a separate router build with its own schema.

```sh
(cd .. && CARGO_TARGET_DIR=mongo-fdw-poc/target-v2 CARGO_PROFILE_DEV_DEBUG=0 cargo build -p router --bin router --no-default-features --features "v2 redis-rs")
# v2/migrations = ../migrations, plus ../v2_compatible_migrations prefixed "8" and ../v2_migrations prefixed "9", as the justfile does
for db in parity_v2_pg parity_v2_mongo; do ./init-db.sh $db v2/migrations; done
PGDATABASE=parity_v2_mongo ./apply.sh $(cat v2/all-tables.txt)
for db in parity_v2_pg parity_v2_mongo; do PGDATABASE=$db ./psql.sh -c "INSERT INTO configs (key, config) VALUES ('payment_callback', '{\"mode\":\"enforced\"}')"; done
ROUTER_BIN=mongo-fdw-poc/target-v2/debug/router ./parity/run-router.sh v2-pg    8095 parity_v2_pg    56383 &
ROUTER_BIN=mongo-fdw-poc/target-v2/debug/router ./parity/run-router.sh v2-mongo 8096 parity_v2_mongo 56384 &
./tests/all_tables.py parity_v2_pg parity_v2_mongo
./parity/v2.py && ./parity/report.py v2.json -v
```

Result: all 53 v2 tables pass the row-level comparison. All 69 `/v2` operations in the v2 spec (74 requests) return
the same status and body on both routers: 54 work, 14 return the same error on both, 1 is not served by the build.
Both routers sent identical statements (144, over 17 tables) and the MongoDB side logged no database error.
The 19 `/v1` paths the v2 spec also lists were not run.

## Concurrency checks that fail

`tests/race.sh 20 10` runs two checks that plain Postgres passes by locking rows:

- **Claim:** 20 sessions each try `UPDATE ... SET config = 'taken' WHERE key = ... AND config = 'new'`. Postgres lets
  exactly one succeed in every round. The MongoDB-backed side let more than one succeed in 7 of 10 rounds.
- **Counter:** 20 sessions each add 1 to a stored number. Postgres lost none of 200 increments; the MongoDB-backed side lost 76.

The cause is the same as the missing rollback: the view-and-trigger layer reads a row, then writes it, with no lock
in between. Sequential tests cannot see this, which is why the parity runs above look clean. The scheduler's process
tracker uses conditional updates of this kind.
