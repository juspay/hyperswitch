#!/usr/bin/env python3
"""Redis KV with the drainer. With KV on for a merchant, the router writes payments to Redis and queues
the SQL on a stream; the drainer replays that SQL into the database later.

  phase 1 (drainers stopped): parity/kv.py flow     run a payment and a refund on both routers
  phase 2 (drainers running): parity/kv.py check    compare what the drainers wrote on each side
"""
import importlib.util, json, os, subprocess, sys
HERE = os.path.dirname(os.path.abspath(__file__)); ROOT = os.path.dirname(HERE)
spec = importlib.util.spec_from_file_location("harness", os.path.join(HERE, "harness.py")); h = importlib.util.module_from_spec(spec); spec.loader.exec_module(h)
h.S.clear()
REDIS = {"pg": "56381", "mongo": "56382"}
STATE = os.path.join(HERE, "kv-state.json")

def q(db, sql):
    return subprocess.run([os.path.join(ROOT, "psql.sh"), "-At", "-c", sql], env=dict(os.environ, PGDATABASE=db), capture_output=True, text=True).stdout.strip()
def stream(port):
    keys = subprocess.run(["redis-cli", "-p", port, "--scan", "--pattern", "*DRAINER_STREAM*"], capture_output=True, text=True).stdout.split()
    return sum(int(subprocess.run(["redis-cli", "-p", port, "xlen", k], capture_output=True, text=True).stdout.strip() or 0) for k in keys)
def state(m):
    out = {}
    for name, side in h.SIDES.items():
        out[name] = {t: int(q(side["db"], f"select count(*) from {t} where merchant_id = '{m}'") or 0) for t in ("payment_intent", "payment_attempt", "refund", "address")}
        out[name]["queued in Redis"] = stream(REDIS[name])
    return out

if sys.argv[1] == "flow":
    M = "kv_" + h.SFX
    h.step("POST /accounts", "admin", {"merchant_id": "{M}", "merchant_name": "KV merchant"}, cap={"PROFILE": "default_profile"})
    h.step("POST /api_keys/{M}", "admin", {"name": "kv", "expiration": "never"}, cap={"KEY": "api_key"})
    h.step("POST /account/{M}/connectors", "api", h.connector("stripe_test", "kv_stripe"), cap={"MCA": "merchant_connector_id"})
    h.step("POST /accounts/{M}/kv", "admin", {"kv_enabled": True}, tag="turn KV on")
    h.step("POST /customers", "api", {"customer_id": "{CUST}", "email": "kv@example.com", "name": "KV User"})
    h.step("POST /payments", "api", h.payment(), cap={"PAY1": "payment_id"}, tag="payment under KV")
    h.step("GET /payments/{PAY1}", "api", tag="retrieve under KV")
    h.step("POST /payments", "api", h.payment(confirm=False, payment_method=None, payment_method_type=None, payment_method_data=None), cap={"PAY2": "payment_id"}, tag="create under KV")
    h.step("POST /payments/{PAY2}", "api", {"amount": 7654}, tag="update under KV")
    h.step("POST /payments/{PAY2}/confirm", "api", {"payment_method": "card", "payment_method_type": "credit", "payment_method_data": {"card": h.CARD}}, tag="confirm under KV")
    h.step("POST /refunds", "api", {"payment_id": "{PAY1}", "amount": 1000, "reason": "kv refund"}, cap={"REF": "refund_id"}, tag="refund under KV")
    h.step("GET /refunds/{REF}", "api", tag="retrieve refund under KV")
    h.step("GET /payments/list", "api", query={"limit": 10}, tag="list under KV")
    h.main(steps=list(h.S), out="kv.json", seed_env=lambda n, s, e: {"M": M, "CUST": "cus_kv_" + h.SFX})
    json.dump({"merchant": M}, open(STATE, "w"))
    print("merchant", M); print("before draining:", json.dumps(state(M), indent=1))
else:
    M = json.load(open(STATE))["merchant"]
    st = state(M); print("after draining:", json.dumps(st, indent=1))
    cols = {"payment_intent": "status, amount, currency, attempt_count, updated_by, description, (metadata->>'order_ref')",
            "payment_attempt": "status, amount, currency, connector, payment_method, payment_method_type, authentication_type, updated_by, error_code",
            "refund": "refund_status, refund_amount, currency, connector, refund_type, refund_reason, updated_by"}
    same = True
    for t, c in cols.items():
        a = q("parity_pg", f"select {c} from {t} where merchant_id = '{M}' order by 1, 2, 3"); b = q("parity_mongo", f"select {c} from {t} where merchant_id = '{M}' order by 1, 2, 3")
        print(f"{t}: {'same' if a == b else 'DIFFERENT'} ({len(a.splitlines())} rows)"); same &= (a == b)
        if a != b: print("  pg   :", a[:300]); print("  mongo:", b[:300])
    print("drained rows equal on both sides:", same)
