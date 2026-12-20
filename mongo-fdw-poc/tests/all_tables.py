#!/usr/bin/env python3
"""Insert, read, update and delete a generated row in every table, on plain Postgres and on the
MongoDB-backed views, and diff the output table by table.

Rows are built from each table's definition in the catalog, so every column type in the schema is
exercised: row A sets every column, row B sets only the columns that have no default.
Usage: tests/all_tables.py <plain_db> <mongo_db>
"""
import os, subprocess, sys
HERE = os.path.dirname(os.path.abspath(__file__)); ROOT = os.path.dirname(HERE)
PLAIN, MONGO = sys.argv[1], sys.argv[2]
SEP = "\x1f"
def q(db, sql):
    out = subprocess.run([os.path.join(ROOT, "psql.sh"), "-At", "-F", SEP, "-c", sql], env=dict(os.environ, PGDATABASE=db), capture_output=True, text=True, check=True).stdout
    return [l.split(SEP) for l in out.splitlines() if l]
def ident(n): return '"' + n.replace('"', '""') + '"'
def lit(t): return "'" + str(t).replace("'", "''") + "'"

tables = [r[0] for r in q(PLAIN, "select c.relname from pg_class c join pg_namespace n on n.oid=c.relnamespace where n.nspname='public' and c.relkind='r' order by 1")]
enums = {}
for name, label in q(PLAIN, "select t.typname, e.enumlabel from pg_enum e join pg_type t on t.oid=e.enumtypid order by e.enumtypid, e.enumsortorder"):
    enums.setdefault(name, []).append(label)

def value(col, variant):
    """A literal for this column; variant 0 for the row, 1 for the update."""
    name, typ, typname, typtype, cat, elem, maxlen = col["name"], col["type"], col["typname"], col["typtype"], col["cat"], col["elem"], col["maxlen"]
    def scalar(tn, tt, full):
        if tt == "e": return lit(enums[tn][min(variant, len(enums[tn]) - 1)]) + "::" + full
        if tn in ("varchar", "text", "bpchar", "name"):
            s = ("u_" if variant else "v_") + name
            return lit(s[:maxlen] if maxlen and maxlen > 0 else s)
        if tn in ("int2", "int4", "int8"): return str(7 + variant)
        if tn in ("float4", "float8", "numeric"): return str(7.5 + variant)
        if tn == "bool": return "true" if not variant else "false"
        if tn == "timestamp": return f"'2026-12-20 10:11:12.12345{6 + variant}'::timestamp"
        if tn == "timestamptz": return f"'2026-12-20 10:11:12.12345{6 + variant}+00'::timestamptz"
        if tn == "date": return f"'2026-12-2{variant}'::date"
        if tn == "bytea": return f"'\\x00ff10{variant}0'::bytea"
        if tn == "jsonb": return lit('{"k": {"n": %d}, "a": [1, 2], "s": "x"}' % variant) + "::jsonb"
        if tn == "json": return lit('{"k": {"n": %d}, "a": [1, 2]}' % variant) + "::json"
        if tn == "uuid": return f"'00000000-0000-4000-8000-00000000000{variant}'::uuid"
        return None
    if cat == "A":
        inner = scalar(col["elem_typname"], col["elem_typtype"], elem)
        return None if inner is None else f"ARRAY[{inner}, {inner}]::{typ}"
    return scalar(typname, typtype, typ)

sql = ["\\set VERBOSITY sqlstate", "\\set ON_ERROR_STOP 0", "\\pset format unaligned", "\\pset tuples_only on"]
skipped = {}
for t in tables:
    cols = [dict(name=r[0], type=r[1], typname=r[2], typtype=r[3], cat=r[4], elem=r[5], elem_typname=r[6], elem_typtype=r[7], notnull=r[8] == "t", default=r[9], maxlen=int(r[10]) if r[10] else 0)
            for r in q(PLAIN, f"""select a.attname, format_type(a.atttypid, a.atttypmod), t.typname, t.typtype, t.typcategory,
                case when t.typcategory='A' then format_type(t.typelem, null) else '' end, coalesce(e.typname,''), coalesce(e.typtype::text,''),
                a.attnotnull, coalesce(pg_get_expr(d.adbin, d.adrelid),''), case when t.typname in ('varchar','bpchar') and a.atttypmod > 4 then a.atttypmod - 4 else 0 end
                from pg_attribute a join pg_type t on t.oid=a.atttypid left join pg_type e on e.oid=t.typelem and t.typcategory='A'
                left join pg_attrdef d on d.adrelid=a.attrelid and d.adnum=a.attnum
                where a.attrelid='public.{ident(t)}'::regclass and a.attnum>0 and not a.attisdropped order by a.attnum""")]
    key = q(PLAIN, f"""select array_to_string(array(select a.attname from unnest(i.indkey) with ordinality k(attnum, ord) join pg_attribute a on a.attrelid=i.indrelid and a.attnum=k.attnum order by k.ord), ',')
                from pg_index i where i.indrelid='public.{ident(t)}'::regclass and i.indisunique and i.indpred is null and not (0 = any(i.indkey)) order by i.indisprimary desc limit 1""")
    keycols = key[0][0].split(",") if key else []
    vals = {c["name"]: value(c, 0) for c in cols}
    bad = [c["name"] for c in cols if vals[c["name"]] is None and c["notnull"] and not c["default"]]
    if bad or not keycols:
        skipped[t] = f"no generated value for {bad}" if bad else "no key"; continue
    volatile = [c["name"] for c in cols if "nextval" in c["default"] or "now()" in c["default"].lower() or "current_timestamp" in c["default"].lower()]
    strip = "".join(f" - {lit(v)}" for v in volatile)
    full = [c for c in cols if vals[c["name"]] is not None]
    minimal = [c for c in cols if vals[c["name"]] is not None and (c["name"] in keycols or (c["notnull"] and not c["default"]))]
    # row B gets different key values so both rows can coexist
    def keyval(c, n):
        v = vals[c["name"]]
        if c["typname"] in ("varchar", "text", "bpchar"):
            s = f"b{n}_" + c["name"]; return lit(s[:c["maxlen"]] if c["maxlen"] else s)
        if c["typname"] in ("int2", "int4", "int8"): return str(900 + n)
        return v
    T = ident(t)
    where = lambda row: " AND ".join(f'{ident(k)} = {row[k]}' for k in keycols)
    rowA = {c["name"]: vals[c["name"]] for c in full}
    rowB = {c["name"]: (keyval(c, 1) if c["name"] in keycols else vals[c["name"]]) for c in minimal}
    upd = [c for c in full if c["name"] not in keycols and value(c, 1) != vals[c["name"]]][:4]
    sql += [f"\\echo ## {t}",
            f"DELETE FROM {T} WHERE {where(rowA)}; DELETE FROM {T} WHERE {where(rowB)};",
            "\\echo insert-all-columns",
            f"INSERT INTO {T} ({', '.join(ident(k) for k in rowA)}) VALUES ({', '.join(rowA.values())}) RETURNING to_jsonb({T}.*){strip};",
            "\\echo insert-required-columns-only",
            f"INSERT INTO {T} ({', '.join(ident(k) for k in rowB)}) VALUES ({', '.join(rowB.values())}) RETURNING to_jsonb({T}.*){strip};",
            "\\echo duplicate", f"INSERT INTO {T} ({', '.join(ident(k) for k in rowA)}) VALUES ({', '.join(rowA.values())});",
            "\\echo read", f"SELECT to_jsonb(x.*){strip} FROM {T} x WHERE {where(rowA)};",
            f"SELECT count(*) FROM {T} WHERE {where(rowA)} OR {where(rowB)};"]
    if upd:
        sql += ["\\echo update", f"UPDATE {T} SET {', '.join(ident(c['name']) + ' = ' + value(c, 1) for c in upd)} WHERE {where(rowA)} RETURNING to_jsonb({T}.*){strip};",
                f"SELECT to_jsonb(x.*){strip} FROM {T} x WHERE {where(rowA)};"]
    sql += ["\\echo delete", f"DELETE FROM {T} WHERE {where(rowA)} RETURNING to_jsonb({T}.*){strip};", f"DELETE FROM {T} WHERE {where(rowB)};",
            f"SELECT count(*) FROM {T} WHERE {where(rowA)} OR {where(rowB)};"]
open(os.path.join(HERE, "all_tables.sql"), "w").write("\n".join(sql) + "\n")
out = {}
for db in (PLAIN, MONGO):
    r = subprocess.run([os.path.join(ROOT, "psql.sh"), "-f", os.path.join(HERE, "all_tables.sql")], env=dict(os.environ, PGDATABASE=db), capture_output=True, text=True)
    text = (r.stdout + r.stderr)
    # interleave is lost between stdout and stderr, so rerun with both merged
    r = subprocess.run(f'{os.path.join(ROOT, "psql.sh")} -f {os.path.join(HERE, "all_tables.sql")} 2>&1', shell=True, env=dict(os.environ, PGDATABASE=db), capture_output=True, text=True)
    cur = None; out[db] = {}
    for line in r.stdout.splitlines():
        if line.startswith("## "): cur = line[3:]; out[db][cur] = []
        elif cur: out[db][cur].append(line.replace(f"all_tables.sql:", ""))
same = diff = unusable = 0; report = []
import re
for t in tables:
    if t in skipped: report.append((t, "skipped", skipped[t])); continue
    a = [re.sub(r"psql:.*?:\d+: ", "", l) for l in out[PLAIN].get(t, [])]; b = [re.sub(r"psql:.*?:\d+: ", "", l) for l in out[MONGO].get(t, [])]
    insert_ok = not any(l.startswith("ERROR") for l in a[:a.index("insert-required-columns-only")] if True) if "insert-required-columns-only" in a else False
    if a == b and insert_ok: same += 1; report.append((t, "identical", f"{len(a)} lines"))
    elif a == b: unusable += 1; report.append((t, "identical, but the generated row was rejected on plain Postgres too", next((l for l in a if l.startswith("ERROR")), "")))
    else:
        diff += 1; i = next((k for k in range(min(len(a), len(b))) if a[k] != b[k]), min(len(a), len(b)))
        report.append((t, "DIFFERENT", f"line {i}: pg={a[i][:150] if i < len(a) else '<end>'!r} mongo={b[i][:150] if i < len(b) else '<end>'!r}"))
import json; json.dump(report, open(os.path.join(HERE, "all_tables.result.json"), "w"), indent=1)
print(f"tables: {len(tables)}  identical: {same}  identical but row rejected on both: {unusable}  different: {diff}  skipped: {len(skipped)}")
for t, v, d in report:
    if v != "identical": print(f"  {t}: {v} | {d[:260]}")
