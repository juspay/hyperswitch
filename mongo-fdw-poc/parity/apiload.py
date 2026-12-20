#!/usr/bin/env python3
"""API latency under concurrent load, one router at a time. Uses calls that need no connector, so the
dummy connector's built-in one-second delay does not hide the database's share.
Usage: parity/apiload.py [requests] [concurrency]
"""
import importlib.util, json, os, statistics, sys, time
from concurrent.futures import ThreadPoolExecutor
HERE = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location("harness", os.path.join(HERE, "harness.py")); h = importlib.util.module_from_spec(spec); spec.loader.exec_module(h)
N = int(sys.argv[1]) if len(sys.argv) > 1 else 400; C = int(sys.argv[2]) if len(sys.argv) > 2 else 16
A = {"Authorization": "admin-api-key=" + h.ADMIN, "api-key": h.ADMIN}
out = {}
for name, side in h.SIDES.items():
    base = side["base"]; m = f"apiload_{h.SFX}"
    h.http(base, "POST", "/accounts", A, {"merchant_id": m, "merchant_name": "API load"})
    _, k = h.http(base, "POST", f"/api_keys/{m}", A, {"name": "load", "expiration": "never"}); K = {"api-key": k["api_key"]}
    def timed(fn):
        def run(i):
            t = time.perf_counter(); st, body = fn(i); return (time.perf_counter() - t) * 1000, st, body
        return run
    def phase(label, fn):
        t0 = time.perf_counter()
        with ThreadPoolExecutor(C) as ex: res = list(ex.map(timed(fn), range(N)))
        wall = time.perf_counter() - t0; lat = sorted(r[0] for r in res); ok = sum(1 for r in res if r[1] == 200)
        out.setdefault(label, {})[name] = dict(p50=statistics.median(lat), p95=lat[int(len(lat) * .95)], p99=lat[int(len(lat) * .99)], rps=N / wall, ok=ok)
        return res
    phase("Create customer", lambda i: h.http(base, "POST", "/customers", K, {"customer_id": f"lc_{i}", "email": f"lc{i}@example.com", "name": "Load"}))
    phase("Retrieve customer", lambda i: h.http(base, "GET", f"/customers/lc_{i}", K, None))
    pays = phase("Create payment (not confirmed)", lambda i: h.http(base, "POST", "/payments", K, {"amount": 1000 + i, "currency": "USD", "confirm": False, "customer_id": f"lc_{i}", "description": "load"}))
    ids = [r[2].get("payment_id") for r in pays if isinstance(r[2], dict)]
    phase("Retrieve payment", lambda i: h.http(base, "GET", f"/payments/{ids[i % len(ids)]}", K, None))
    phase("Update payment", lambda i: h.http(base, "POST", f"/payments/{ids[i % len(ids)]}", K, {"amount": 2000 + i}))
    phase("List payments of one customer", lambda i: h.http(base, "GET", f"/payments/list?limit=10&customer_id=lc_{i}", K, None))
json.dump(out, open(os.path.join(HERE, "apiload.json"), "w"), indent=1)
print(f"{N} requests per call type, {C} at a time (ms)")
print(f"{'call':32s} {'pg p50':>7s} {'mongo p50':>9s} {'pg p95':>7s} {'mongo p95':>9s} {'pg req/s':>8s} {'mongo req/s':>11s} {'ok pg/mongo':>12s}")
for label, v in out.items():
    a, b = v["pg"], v["mongo"]
    print(f"{label:32s} {a['p50']:7.1f} {b['p50']:9.1f} {a['p95']:7.1f} {b['p95']:9.1f} {a['rps']:8.0f} {b['rps']:11.0f} {a['ok']:>5d}/{b['ok']}")
