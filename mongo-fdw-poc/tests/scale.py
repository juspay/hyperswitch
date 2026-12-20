#!/usr/bin/env python3
"""How query time grows with table size, on plain Postgres and on the MongoDB-backed views.

Seeds the same generated payments (one intent and one attempt each) for one merchant on both
databases, then times the statements the router really sends for payments, as prepared statements
with bound parameters.

Usage: tests/scale.py seed <rows>     bring both databases up to <rows> generated payments
       tests/scale.py time [runs]     time each query on both databases, print medians in ms
"""
import json
import os
import re
import statistics
import subprocess
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__)); ROOT = os.path.dirname(HERE)
DBS = {"pg": "parity_pg", "mongo": "parity_mongo"}
M = "load_merchant"


def psql(db, sql, timing=False):
    args = [os.path.join(ROOT, "psql.sh"), "-At"]
    r = subprocess.run(args, input=("\\timing on\n" if timing else "") + sql, env=dict(os.environ, PGDATABASE=db), capture_output=True, text=True)
    if r.returncode != 0:
        sys.exit(f"{db}: {r.stderr.strip()[:400]}")
    return r.stdout


def count(db):
    return int(psql(db, f"SELECT count(*) FROM payment_intent WHERE processor_merchant_id = '{M}';").strip())


def seed(target):
    for name, db in DBS.items():
        have = count(db)
        if have >= target:
            print(f"{name}: already {have} rows"); continue
        t0 = time.time()
        # i -> deterministic values, identical on both sides
        psql(db, f"""
INSERT INTO payment_intent (payment_id, merchant_id, processor_merchant_id, status, amount, currency, customer_id, description,
                            created_at, modified_at, metadata, profile_id, active_attempt_id, attempt_count, organization_id)
SELECT 'load_pay_' || i, '{M}', '{M}',
       (ARRAY['succeeded','succeeded','succeeded','succeeded','succeeded','succeeded','succeeded','failed','failed','processing'])[1 + i % 10]::"IntentStatus",
       1000 + (i * 37) % 90000, (ARRAY['USD','EUR','GBP'])[1 + i % 3]::"Currency", 'load_cus_' || (i % 1000), 'generated payment ' || i,
       timestamp '2026-11-20 00:00:00' + (i * interval '26 seconds'), timestamp '2026-11-20 00:00:00' + (i * interval '26 seconds'),
       jsonb_build_object('order_ref', 'order-' || i, 'tags', jsonb_build_array('a', 'b')), 'load_profile', 'load_pay_' || i || '_1', 1, 'load_org'
FROM generate_series({have + 1}, {target}) AS i;
INSERT INTO payment_attempt (payment_id, merchant_id, processor_merchant_id, attempt_id, status, amount, currency, connector, payment_method,
                             payment_method_type, created_at, modified_at, confirm, profile_id, organization_id, authentication_type)
SELECT 'load_pay_' || i, '{M}', '{M}', 'load_pay_' || i || '_1',
       (ARRAY['charged','charged','charged','charged','charged','charged','charged','failure','failure','pending'])[1 + i % 10]::"AttemptStatus",
       1000 + (i * 37) % 90000, (ARRAY['USD','EUR','GBP'])[1 + i % 3]::"Currency", (ARRAY['stripe_test','paypal_test'])[1 + i % 2],
       'card', 'credit', timestamp '2026-11-20 00:00:00' + (i * interval '26 seconds'), timestamp '2026-11-20 00:00:00' + (i * interval '26 seconds'),
       true, 'load_profile', 'load_org', 'no_three_ds'::"AuthenticationType"
FROM generate_series({have + 1}, {target}) AS i;""")
        took = time.time() - t0
        print(f"{name}: seeded {target - have} payments in {took:.0f} s ({(took * 1000) / (2 * (target - have)):.2f} ms per row)")


QUERIES = [
    ("Payment by id", "one row by key",
     "PREPARE q(text, text) AS SELECT * FROM payment_intent WHERE processor_merchant_id = $1 AND payment_id = $2;",
     "EXECUTE q('{M}', 'load_pay_{MID}');"),
    ("Attempt by id", "one row by key",
     "PREPARE q(text, text, text) AS SELECT * FROM payment_attempt WHERE payment_id = $1 AND processor_merchant_id = $2 AND attempt_id = $3;",
     "EXECUTE q('load_pay_{MID}', '{M}', 'load_pay_{MID}_1');"),
    ("Successful attempt of a payment", "key plus status filter, newest first",
     """PREPARE q(text, text, "AttemptStatus", "AttemptStatus", bigint) AS SELECT * FROM payment_attempt WHERE payment_id = $1 AND processor_merchant_id = $2 AND (status = $3 OR status = $4) AND attempt_id IS NOT NULL ORDER BY modified_at DESC LIMIT $5;""",
     "EXECUTE q('load_pay_{MID}', '{M}', 'charged', 'partial_charged', 1);"),
    ("A customer's payments, newest 10", "one customer of 1,000, sorted, limited",
     "PREPARE q(text, text, bigint, bigint) AS SELECT * FROM payment_intent WHERE processor_merchant_id = $1 AND customer_id = $2 ORDER BY created_at DESC LIMIT $3 OFFSET $4;",
     "EXECUTE q('{M}', 'load_cus_7', 10, 0);"),
    ("Merchant's newest 20 payments", "whole merchant, sorted, limited",
     "PREPARE q(text, bigint) AS SELECT * FROM payment_intent WHERE processor_merchant_id = $1 ORDER BY created_at DESC LIMIT $2;",
     "EXECUTE q('{M}', 20);"),
    ("Newest 20 by connector (join)", "payment joined to its attempt, filtered on the attempt",
     """PREPARE q(text, text[], bigint) AS SELECT pi.*, pa.connector FROM payment_intent pi INNER JOIN payment_attempt pa ON pa.attempt_id = pi.active_attempt_id AND pa.processor_merchant_id = pi.processor_merchant_id WHERE pi.processor_merchant_id = $1 AND pa.connector = ANY($2) ORDER BY pi.created_at DESC LIMIT $3;""",
     "EXECUTE q('{M}', '{{stripe_test}}', 20);"),
    ("Count by status", "whole merchant, grouped",
     "PREPARE q(text, timestamp) AS SELECT status, count(*) FROM payment_intent WHERE processor_merchant_id = $1 AND created_at >= $2 GROUP BY status;",
     "EXECUTE q('{M}', '2026-11-20 00:00:00');"),
    ("Update a payment, return it", "one row by key",
     """PREPARE q("IntentStatus", timestamp, text, text) AS UPDATE payment_intent SET status = $1, modified_at = $2 WHERE payment_id = $3 AND processor_merchant_id = $4 RETURNING *;""",
     "EXECUTE q('succeeded', clock_timestamp()::timestamp, 'load_pay_{MID}', '{M}');"),
]


def timeit(runs):
    n = count(DBS["pg"]); assert n == count(DBS["mongo"]), "the two databases hold different row counts"
    out = {"rows": n, "queries": []}
    for label, what, prepare, execute in QUERIES:
        row = {"query": label, "what": what}
        for name, db in DBS.items():
            ex = execute.replace("{M}", M).replace("{MID}", str(n // 2))
            text = psql(db, prepare + "\n" + (ex + "\n") * (runs + 1), timing=True)
            times = [float(x) for x in re.findall(r"^Time: ([\d.]+) ms", text, re.M)][2:]   # drop PREPARE and the first, cold, run
            row[name] = statistics.median(times)
        row["ratio"] = row["mongo"] / row["pg"]
        out["queries"].append(row)
    # inserts: one row at a time, as the router does
    for name, db in DBS.items():
        stmts = "".join(f"INSERT INTO payment_intent (payment_id, merchant_id, processor_merchant_id, status, amount, created_at, modified_at) VALUES ('load_tmp_{i}', '{M}_tmp', '{M}_tmp', 'processing', 100, now(), now()) RETURNING payment_id;\n" for i in range(runs))
        text = psql(db, stmts, timing=True)
        ins = statistics.median([float(x) for x in re.findall(r"^Time: ([\d.]+) ms", text, re.M)])
        psql(db, f"DELETE FROM payment_intent WHERE processor_merchant_id = '{M}_tmp';")
        out.setdefault("insert", {})[name] = ins
    out["queries"].append({"query": "Insert a payment, return it", "what": "one row", "pg": out["insert"]["pg"], "mongo": out["insert"]["mongo"], "ratio": out["insert"]["mongo"] / out["insert"]["pg"]})
    json.dump(out, open(os.path.join(HERE, f"scale-{n}.json"), "w"), indent=1)
    print(f"rows per table: {n}   (median of {runs} runs, ms)")
    print(f"{'query':36s} {'Postgres':>10s} {'MongoDB':>10s} {'ratio':>8s}")
    for r in out["queries"]:
        print(f"{r['query']:36s} {r['pg']:10.2f} {r['mongo']:10.2f} {r['ratio']:7.1f}x")


if __name__ == "__main__":
    if sys.argv[1] == "seed":
        seed(int(sys.argv[2]))
    else:
        timeit(int(sys.argv[2]) if len(sys.argv) > 2 else 15)
