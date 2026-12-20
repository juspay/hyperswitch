#!/usr/bin/env python3
"""Generate the MongoDB-backed replacement for a Hyperswitch table.

For each table named on the command line this reads the table's definition from the
POC Postgres catalog and writes two files into ./out:

  <table>.sql        renames the real table to <table>_pg (kept as a reference), then
                     creates a foreign table <table>_ft backed by a MongoDB collection,
                     a view with the original name and column types, the view's
                     column defaults, and INSTEAD OF triggers for insert/update/delete.
  <table>.mongo.js   creates the MongoDB indexes that mirror the table's Postgres indexes.

Hyperswitch keeps querying the original table name and sees the original column types.

Type mapping, chosen from tests against mongo_fdw 5.6.0:
  enum                 stored as a string; the view casts it back to the enum type
  jsonb / json         stored as a native document or array; a bare scalar is wrapped as
                       {"__scalar": value} because mongo_fdw reads scalars back as NULL
  arrays               stored as a native array; the view rebuilds the Postgres array
  timestamp, numeric   stored as text, because a MongoDB date keeps only milliseconds
                       and mongo_fdw reads numerics through a double
  everything else      stored natively (string, integer, boolean, binary)

Usage: ./generate.py payment_intent [more_tables...]
"""
import os
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
SEP = "\x1f"
MONGO_DB = os.environ.get("PGDATABASE", "hyperswitch_db")  # one MongoDB database per Postgres database
SCHEMA = "public"
# Types mongo_fdw both reads and writes, kept as they are in the foreign table.
NATIVE = {"int2", "int4", "int8", "float4", "float8", "bool", "bpchar", "varchar", "text", "bytea"}


def q(sql):
    """Run a catalog query and return rows as lists of strings."""
    out = subprocess.run(
        [os.path.join(HERE, "psql.sh"), "-At", "-F", SEP, "-c", sql],
        check=True, capture_output=True, text=True,
    ).stdout
    return [line.split(SEP) for line in out.splitlines() if line]


def ident(name):
    return '"' + name.replace('"', '""') + '"'


def lit(text):
    return "'" + text.replace("'", "''") + "'"


class Column:
    def __init__(self, row):
        (self.name, self.type, self.typname, self.typtype, self.category,
         self.elem_type, self.elem_typname, notnull, self.default) = row
        self.notnull = notnull == "t"
        self.default = self.default or None

    # --- how the column is declared in the foreign table ---
    def ft_type(self):
        if self.category == "A" or self.typname in ("json", "jsonb"):
            return "json"
        if self.typname in NATIVE and self.typtype != "e":
            return self.type
        return "text"

    # --- foreign-table value -> original type (used by the view) ---
    def read(self, src):
        c = f"{src}.{ident(self.name)}"
        if self.category == "A":
            if self.elem_typname in ("json", "jsonb"):
                inner = f"SELECT e::{self.elem_type} FROM json_array_elements({c}) WITH ORDINALITY AS t(e, ord) ORDER BY ord"
            else:
                inner = f"SELECT e::{self.elem_type} FROM json_array_elements_text({c}) WITH ORDINALITY AS t(e, ord) ORDER BY ord"
            return f"CASE WHEN {c} IS NULL THEN NULL ELSE ARRAY({inner})::{self.type} END"
        if self.typname == "jsonb":
            return (f"CASE WHEN json_typeof({c}) = 'object' AND ({c}::jsonb) ? '__scalar' "
                    f"THEN ({c}::jsonb) -> '__scalar' ELSE {c}::jsonb END")
        if self.typname == "json":
            return (f"CASE WHEN json_typeof({c}) = 'object' AND ({c}::jsonb) ? '__scalar' "
                    f"THEN {c} -> '__scalar' ELSE {c} END")
        if self.ft_type() == "text" and self.typname != "text":
            return f"{c}::{self.type}"
        return c

    # --- original value -> foreign-table value (used by the triggers) ---
    def write(self, src):
        c = f"{src}.{ident(self.name)}"
        if self.category == "A":
            return f"to_json({c})"
        if self.typname == "jsonb":
            return (f"CASE WHEN {c} IS NULL THEN NULL WHEN jsonb_typeof({c}) IN ('object', 'array') "
                    f"THEN {c}::json ELSE json_build_object('__scalar', {c}) END")
        if self.typname == "json":
            return (f"CASE WHEN {c} IS NULL THEN NULL WHEN json_typeof({c}) IN ('object', 'array') "
                    f"THEN {c} ELSE json_build_object('__scalar', {c}) END")
        if self.ft_type() == "text" and self.typname != "text":
            return f"{c}::text"
        return c


def source_relation(table):
    """The ordinary table to read the definition from: <table>_pg once converted, else <table>."""
    for name in (table + "_pg", table):
        kind = q(f"SELECT c.relkind FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace "
                 f"WHERE n.nspname = {lit(SCHEMA)} AND c.relname = {lit(name)}")
        if kind and kind[0][0] == "r":
            return name
    sys.exit(f"{table}: no ordinary table named {table} or {table}_pg in schema {SCHEMA}")


def load(table):
    src = source_relation(table)
    rel = lit(f"{SCHEMA}.{ident(src)}")
    cols = [Column(r) for r in q(f"""
        SELECT a.attname, format_type(a.atttypid, a.atttypmod), t.typname, t.typtype, t.typcategory,
               CASE WHEN t.typelem <> 0 AND t.typcategory = 'A' THEN format_type(t.typelem, NULL) ELSE '' END,
               COALESCE(e.typname, ''), a.attnotnull, COALESCE(pg_get_expr(d.adbin, d.adrelid), '')
        FROM pg_attribute a
        JOIN pg_type t ON t.oid = a.atttypid
        LEFT JOIN pg_type e ON e.oid = t.typelem AND t.typcategory = 'A'
        LEFT JOIN pg_attrdef d ON d.adrelid = a.attrelid AND d.adnum = a.attnum
        WHERE a.attrelid = {rel}::regclass AND a.attnum > 0 AND NOT a.attisdropped
        ORDER BY a.attnum""")]
    indexes = []
    for name, primary, unique, columns, partial, has_expr in q(f"""
        SELECT c.relname, i.indisprimary, i.indisunique,
               array_to_string(ARRAY(SELECT a.attname FROM unnest(i.indkey) WITH ORDINALITY k(attnum, ord)
                                     JOIN pg_attribute a ON a.attrelid = i.indrelid AND a.attnum = k.attnum
                                     ORDER BY k.ord), ','),
               i.indpred IS NOT NULL, 0 = ANY(i.indkey)
        FROM pg_index i JOIN pg_class c ON c.oid = i.indexrelid
        WHERE i.indrelid = {rel}::regclass ORDER BY i.indisprimary DESC, c.relname"""):
        indexes.append(dict(name=name, primary=primary == "t", unique=unique == "t",
                            columns=columns.split(",") if columns else [],
                            simple=partial == "f" and has_expr == "f"))
    return src, cols, indexes


def generate(table):
    src, cols, indexes = load(table)
    by_name = {c.name: c for c in cols}
    ft, view, ref = f"{table}_ft", table, f"{table}_pg"
    S = ident(SCHEMA)
    FT, VIEW, REF = f"{S}.{ident(ft)}", f"{S}.{ident(view)}", f"{S}.{ident(ref)}"
    # The update and delete triggers address a row by its key: the primary key, or failing
    # that the first plain unique index.
    pk = next((i for i in indexes if i["primary"]), None) or next((i for i in indexes if i["unique"] and i["simple"]), None)
    if not pk:
        sys.exit(f"{table}: no primary key or unique index; the update and delete triggers need one")

    def match(row, columns):
        return " AND ".join(f"f.{ident(c)} = {by_name[c].write(row)}" for c in columns)

    o = []
    o.append(f"-- Generated by generate.py from {SCHEMA}.{src}. Do not edit by hand.\nBEGIN;\n")
    if src == table:
        o.append(f"ALTER TABLE {VIEW} RENAME TO {ident(ref)};\n")
    o.append(f"DROP VIEW IF EXISTS {VIEW};\nDROP FOREIGN TABLE IF EXISTS {FT};\n")

    o.append(f"CREATE FOREIGN TABLE {FT} (\n    _id name,\n" +
             ",\n".join(f"    {ident(c.name)} {c.ft_type()}" for c in cols) +
             f"\n) SERVER mongo_server OPTIONS (database {lit(MONGO_DB)}, collection {lit(table)});\n")

    o.append(f"CREATE VIEW {VIEW} AS SELECT\n" +
             ",\n".join(f"    {c.read('f')} AS {ident(c.name)}" for c in cols) +
             f"\nFROM {FT} f;\n")

    for c in cols:
        if c.default:
            o.append(f"ALTER VIEW {VIEW} ALTER COLUMN {ident(c.name)} SET DEFAULT {c.default};")
    o.append("")

    # insert: enforce NOT NULL and unique keys as the real table would, then write to MongoDB
    checks = []
    for c in cols:
        if c.notnull:
            checks.append(
                f"    IF NEW.{ident(c.name)} IS NULL THEN\n"
                f"        RAISE not_null_violation USING MESSAGE = 'null value in column \"{c.name}\" of relation \"{table}\" violates not-null constraint', COLUMN = {lit(c.name)}, TABLE = {lit(table)};\n"
                f"    END IF;")
    skipped = []
    for i in indexes:
        if not i["unique"]:
            continue
        if not i["simple"]:
            skipped.append(i["name"])
            continue
        checks.append(
            f"    IF EXISTS (SELECT 1 FROM {FT} f WHERE {match('NEW', i['columns'])}) THEN\n"
            f"        RAISE unique_violation USING MESSAGE = 'duplicate key value violates unique constraint \"{i['name']}\"', CONSTRAINT = {lit(i['name'])}, TABLE = {lit(table)};\n"
            f"    END IF;")
    for name in skipped:
        o.append(f"-- unique index {name} is partial or on an expression: not enforced in this POC")
    fn = lambda suffix: f"{S}.{ident(table + '_mongo_' + suffix)}"
    o.append(f"CREATE OR REPLACE FUNCTION {fn('ins')}() RETURNS trigger LANGUAGE plpgsql AS $fn$\nDECLARE\n    hint text;\nBEGIN\n" +
             "\n".join(checks) +
             f"\n    BEGIN\n        INSERT INTO {FT} (" + ", ".join(ident(c.name) for c in cols) + ")\n        VALUES (" +
             ",\n                ".join(c.write("NEW") for c in cols) +
             ");\n    EXCEPTION WHEN OTHERS THEN\n"
             "        -- Two inserts of one key at the same moment both pass the check above. MongoDB's unique\n"
             "        -- index then rejects the second (error E11000); report it as Postgres would.\n"
             "        GET STACKED DIAGNOSTICS hint = PG_EXCEPTION_HINT;\n"
             "        IF hint LIKE '%E11000%' THEN\n"
             f"            RAISE unique_violation USING MESSAGE = 'duplicate key value violates unique constraint \"{pk['name']}\"', CONSTRAINT = {lit(pk['name'])}, TABLE = {lit(table)};\n"
             "        END IF;\n        RAISE;\n    END;\n    RETURN NEW;\nEND\n$fn$;\n")

    # update: write only the columns whose value changed, so two updates to different columns
    # of one row do not overwrite each other, then return the row as MongoDB now holds it.
    def changed(c):
        a, b = f"NEW.{ident(c.name)}", f"OLD.{ident(c.name)}"
        if c.typname == "json" or (c.category == "A" and c.elem_typname == "json"):
            # json, and so json[], has no equality operator: compare the text form
            a, b = a + "::text", b + "::text"
        return f"{a} IS DISTINCT FROM {b}"
    sets = "\n".join(
        f"    IF {changed(c)} THEN sets := sets || {lit(', ' + ident(c.name) + ' = ' + c.write('($1)'))}; END IF;"
        for c in cols)
    # A key column that allows NULL (possible when the key is a unique index) must match NULL to NULL.
    eq = lambda c: "=" if by_name[c].notnull else "IS NOT DISTINCT FROM"
    where_dyn = " AND ".join(f"f.{ident(c)} {eq(c)} {by_name[c].write('($2)')}" for c in pk["columns"])
    where_new = " AND ".join(f"v.{ident(c)} {eq(c)} NEW.{ident(c)}" for c in pk["columns"])
    where_old = " AND ".join(f"f.{ident(c)} {eq(c)} {by_name[c].write('OLD')}" for c in pk["columns"])
    o.append(f"CREATE OR REPLACE FUNCTION {fn('upd')}() RETURNS trigger LANGUAGE plpgsql AS $fn$\n"
             f"DECLARE\n    sets text := '';\n    written bigint;\nBEGIN\n{sets}\n"
             f"    IF sets = '' THEN\n        RETURN NEW;\n    END IF;\n"
             f"    EXECUTE 'UPDATE {FT} f SET ' || substr(sets, 3) || {lit(' WHERE ' + where_dyn)} USING NEW, OLD;\n"
             f"    GET DIAGNOSTICS written = ROW_COUNT;\n"
             f"    IF written = 0 THEN\n        RETURN NULL;  -- nothing was written: report zero rows, as Postgres would\n    END IF;\n"
             f"    SELECT v.* INTO NEW FROM {VIEW} v WHERE {where_new};\n"
             f"    RETURN NEW;\nEND\n$fn$;\n")

    o.append(f"CREATE OR REPLACE FUNCTION {fn('del')}() RETURNS trigger LANGUAGE plpgsql AS $fn$\nBEGIN\n"
             f"    DELETE FROM {FT} f WHERE {where_old};\n"
             f"    IF NOT FOUND THEN\n        RETURN NULL;\n    END IF;\n    RETURN OLD;\nEND\n$fn$;\n")

    for suffix, event in (("ins", "INSERT"), ("upd", "UPDATE"), ("del", "DELETE")):
        o.append(f"CREATE TRIGGER {ident(table + '_mongo_' + suffix)} INSTEAD OF {event} ON {VIEW} "
                 f"FOR EACH ROW EXECUTE FUNCTION {fn(suffix)}();")
    o.append("\nCOMMIT;\n")

    js = [f"// Generated by generate.py: MongoDB indexes mirroring the Postgres indexes of {table}.",
          f"const c = db.getSiblingDB({MONGO_DB!r}).getCollection({table!r});"]
    for i in indexes:
        if not i["simple"] or not i["columns"]:
            js.append(f"// skipped {i['name']}: partial or expression index")
            continue
        keys = ", ".join(f"{c!r}: 1" for c in i["columns"])
        # Only the primary key is unique in MongoDB: its columns are NOT NULL. MongoDB treats
        # missing values as equal, so other unique indexes (which allow NULLs) are not mirrored as unique.
        opts = f"{{ name: {i['name']!r}, unique: true }}" if i is pk else f"{{ name: {i['name']!r} }}"
        js.append(f"c.createIndex({{ {keys} }}, {opts});")
    js.append("print(c.getIndexes().map(i => i.name).join(', '));")

    os.makedirs(os.path.join(HERE, "out"), exist_ok=True)
    with open(os.path.join(HERE, "out", f"{table}.sql"), "w") as f:
        f.write("\n".join(o))
    with open(os.path.join(HERE, "out", f"{table}.mongo.js"), "w") as f:
        f.write("\n".join(js) + "\n")
    kinds = {}
    for c in cols:
        kind = ("array" if c.category == "A" else "json" if c.typname in ("json", "jsonb")
                else "enum" if c.typtype == "e" else "native" if c.ft_type() != "text" or c.typname == "text" else "as text")
        kinds[kind] = kinds.get(kind, 0) + 1
    print(f"{table}: {len(cols)} columns ({', '.join(f'{v} {k}' for k, v in sorted(kinds.items()))}); "
          f"primary key ({', '.join(pk['columns'])}); {sum(1 for i in indexes if i['unique'] and i['simple'])} unique checks")


if __name__ == "__main__":
    if len(sys.argv) < 2:
        sys.exit(__doc__)
    for t in sys.argv[1:]:
        generate(t)
