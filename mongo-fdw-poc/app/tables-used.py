#!/usr/bin/env python3
"""Summarise a Postgres statement log: which tables the application touched, and with what."""
import collections, re, sys
ops = collections.defaultdict(collections.Counter)
feat = collections.Counter()
n = 0
for line in open(sys.argv[1]):
    m = re.search(r'(?:execute [^:]*|statement): (.*)', line)
    if not m:
        continue
    sql = m.group(1).strip()
    if 'pg_type' in sql or 'pg_catalog' in sql:
        feat['type lookup in pg_type'] += 1
        continue
    if sql.upper().startswith(('SET ', 'SHOW', 'BEGIN', 'COMMIT', 'ROLLBACK', 'SELECT 1')):
        feat[sql.split()[0].upper()] += 1
        continue
    n += 1
    verb = sql.split()[0].upper()
    for t in dict.fromkeys(re.findall(r'(?:FROM|INTO|UPDATE|JOIN)\s+\(?"?([a-z_]+)"?', sql)):
        ops[t][verb] += 1
    for name, needle in (('RETURNING', 'RETURNING'), ('JOIN', ' JOIN '), ('ON CONFLICT', 'ON CONFLICT'),
                         ('= ANY / IN', '= ANY('), ('OFFSET', 'OFFSET'), ('COUNT', 'COUNT('), ('DISTINCT', 'DISTINCT')):
        if needle in sql.upper():
            feat[name] += 1
print('application statements:', n)
print(f"{'table':30s} SELECT INSERT UPDATE DELETE")
for t, c in sorted(ops.items(), key=lambda kv: -sum(kv[1].values())):
    print(f"{t:30s} {c['SELECT']:6d} {c['INSERT']:6d} {c['UPDATE']:6d} {c['DELETE']:6d}")
print('features:', dict(feat))
if len(sys.argv) > 2:
    open(sys.argv[2], 'w').write("\n".join(sorted(ops)) + "\n")
