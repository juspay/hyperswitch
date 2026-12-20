#!/usr/bin/env python3
"""Summarise parity/results.json: one verdict per spec operation."""
import collections, json, os, re, sys
HERE = os.path.dirname(os.path.abspath(__file__))
SRC = next((a for a in sys.argv[1:] if a.endswith(".json")), "results.json")
d = json.load(open(os.path.join(HERE, SRC)))
def msg(b):
    if isinstance(b, dict):
        e = b.get("error") if isinstance(b.get("error"), dict) else b
        return (str(e.get("code", "")) + " " + str(e.get("message", e.get("non_json", "")))).strip()
    return ""
def verdict(r):
    a, b = r["sides"]["pg"], r["sides"]["mongo"]
    if a["status"] != b["status"]: return "DIFFERENT status"
    # A list whose items match but arrive in another order. Checked separately: these lists come back in
    # a random order from one call to the next on plain Postgres too.
    if r["diffs"] and r["order_only"]: return "works, same (list order varies on both)"
    if r["diffs"]: return "DIFFERENT body"
    if b["db_errors"]: return "same response, database error on MongoDB side"
    ok = 200 <= a["status"] < 300
    touched = bool(a["statements"])
    if ok: return "works, same" if touched else "works, same (no database call)"
    m = msg(a["body"])
    if "Unrecognized request URL" in m or a["status"] == 405: return "not in this build"
    return "same error, database reached" if touched else "same error, before the database"
rows = []
for r in d["results"]:
    a, b = r["sides"]["pg"], r["sides"]["mongo"]
    rows.append(dict(n=r["n"], op=f'{r["method"]} {r["spec"]}', tag=r["tag"] or "", status=f'{a["status"]}/{b["status"]}', verdict=verdict(r),
                     pg_sql=len(a["statements"]), mongo_sql=len(b["statements"]), note=msg(a["body"])[:110] if a["status"] >= 400 else "", diffs=r["diffs"][:4]))
json.dump(rows, open(os.path.join(HERE, "report.json" if SRC == "results.json" else SRC.replace(".json", ".report.json")), "w"), indent=1)
if "-v" in sys.argv:
    for x in rows: print(f'{x["n"]:3d} {x["op"][:66]:66s} {x["status"]} sql {x["pg_sql"]:2d}/{x["mongo_sql"]:2d}  {x["verdict"]}  {x["note"][:60]}')
print("requests:", len(rows))
for v, n in collections.Counter(x["verdict"] for x in rows).most_common(): print(f"  {n:3d}  {v}")
ops = collections.defaultdict(list)
for x in rows: ops[x["op"]].append(x["verdict"])
print("spec operations:", len(ops))
