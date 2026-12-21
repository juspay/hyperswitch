-- Reads the Postgres catalog after every migration has run and prints the MongoDB runtime schema
-- as one JSON document. The Mongo store builds its validators, indexes, defaults and field
-- encodings from this file, so it keeps every check Postgres enforces today.
CREATE FUNCTION pg_temp.eval_jsonb(expr text) RETURNS jsonb LANGUAGE plpgsql AS $$
DECLARE
    result jsonb;
BEGIN
    EXECUTE 'SELECT to_jsonb(' || expr || ')' INTO result;
    RETURN result;
END
$$;

WITH cols AS (
    SELECT
        c.table_name,
        c.ordinal_position,
        jsonb_strip_nulls(jsonb_build_object(
            'name', c.column_name,
            'type', CASE
                WHEN c.data_type = 'ARRAY' THEN 'array'
                WHEN c.data_type = 'USER-DEFINED' THEN 'enum'
                ELSE c.udt_name
            END,
            'element', CASE
                WHEN c.data_type = 'ARRAY' THEN
                    CASE WHEN et.typtype = 'e' THEN 'enum' ELSE ltrim(c.udt_name, '_') END
            END,
            'enum', CASE
                WHEN c.data_type = 'USER-DEFINED' THEN c.udt_name
                WHEN c.data_type = 'ARRAY' AND et.typtype = 'e' THEN et.typname
            END,
            'nullable', c.is_nullable = 'YES',
            'max_length', c.character_maximum_length,
            'default', CASE
                WHEN c.column_default IS NULL OR c.column_default LIKE 'NULL::%' THEN NULL
                WHEN c.column_default LIKE 'nextval(%' THEN jsonb_build_object(
                    'kind', 'sequence',
                    'name', substring(c.column_default FROM $$nextval\('([^']+)'$$))
                WHEN c.column_default IN ('now()', '(now())::timestamp without time zone', 'CURRENT_TIMESTAMP') THEN
                    jsonb_build_object('kind', 'now')
                WHEN c.column_default = '(EXTRACT(epoch FROM now()))::text' THEN
                    jsonb_build_object('kind', 'epoch_seconds_text')
                ELSE jsonb_build_object('kind', 'literal', 'value', pg_temp.eval_jsonb(c.column_default))
            END
        )) AS col
    FROM information_schema.columns c
    LEFT JOIN pg_type t ON t.typname = c.udt_name
    LEFT JOIN pg_type et ON et.oid = t.typelem
    WHERE c.table_schema = 'public' AND c.table_name <> '__diesel_schema_migrations'
),
idx AS (
    SELECT
        tc.relname AS table_name,
        i.indisprimary,
        i.indisunique,
        jsonb_strip_nulls(jsonb_build_object(
            'name', ic.relname,
            'columns', (
                SELECT jsonb_agg(
                    COALESCE(a.attname, pg_get_indexdef(i.indexrelid, k.n::int, true))
                    ORDER BY k.n)
                FROM unnest(i.indkey) WITH ORDINALITY AS k(attnum, n)
                LEFT JOIN pg_attribute a ON a.attrelid = i.indrelid AND a.attnum = k.attnum AND k.attnum > 0
            ),
            'predicate', pg_get_expr(i.indpred, i.indrelid),
            'expression', CASE WHEN i.indexprs IS NOT NULL THEN true END
        )) AS ix
    FROM pg_index i
    JOIN pg_class ic ON ic.oid = i.indexrelid
    JOIN pg_class tc ON tc.oid = i.indrelid
    JOIN pg_namespace n ON n.oid = tc.relnamespace
    WHERE n.nspname = 'public' AND tc.relname <> '__diesel_schema_migrations'
),
tables AS (
    SELECT
        t.table_name,
        jsonb_build_object(
            'columns', (SELECT jsonb_agg(col ORDER BY ordinal_position) FROM cols WHERE cols.table_name = t.table_name),
            'primary_key', COALESCE((SELECT ix -> 'columns' FROM idx WHERE idx.table_name = t.table_name AND indisprimary), '[]'::jsonb),
            'unique', COALESCE((SELECT jsonb_agg(ix ORDER BY ix ->> 'name') FROM idx
                                WHERE idx.table_name = t.table_name AND indisunique AND NOT indisprimary), '[]'),
            'indexes', COALESCE((SELECT jsonb_agg(ix ORDER BY ix ->> 'name') FROM idx
                                 WHERE idx.table_name = t.table_name AND NOT indisunique), '[]')
        ) AS body
    FROM information_schema.tables t
    WHERE t.table_schema = 'public' AND t.table_type = 'BASE TABLE' AND t.table_name <> '__diesel_schema_migrations'
)
SELECT jsonb_pretty(jsonb_build_object(
    'version', (SELECT max(version) FROM __diesel_schema_migrations),
    'tables', (SELECT jsonb_object_agg(table_name, body) FROM tables),
    'enums', (
        SELECT jsonb_object_agg(typname, labels)
        FROM (
            SELECT t.typname, jsonb_agg(e.enumlabel ORDER BY e.enumsortorder) AS labels
            FROM pg_type t JOIN pg_enum e ON e.enumtypid = t.oid
            GROUP BY t.typname
        ) x
    )
));
