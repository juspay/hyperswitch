-- Runs against whichever relation :T names. Statements mirror what Hyperswitch sends:
-- prepared statements with typed parameters, RETURNING on writes, filters on enums and lists.
\set VERBOSITY sqlstate
\set ON_ERROR_STOP 0
\pset format unaligned
\pset tuples_only on
DELETE FROM :"T" WHERE merchant_id = 'poc_merchant';

\echo == 1 insert, returning the row (database defaults fill the unset columns)
PREPARE ins(text, text, "IntentStatus", bigint, "Currency", jsonb, timestamp, timestamp, jsonb[], json, bytea, "FutureUsage", jsonb, jsonb, text) AS
  INSERT INTO :"T" (payment_id, merchant_id, status, amount, currency, metadata, created_at, modified_at,
                    order_details, connector_metadata, customer_details, setup_future_usage, tax_details, frm_metadata, description)
  VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15)
  RETURNING to_jsonb(:"T".*);
EXECUTE ins('pay_poc_1', 'poc_merchant', 'requires_payment_method', 6540, 'USD',
            '{"order": {"id": "o1", "tags": ["a", "b"]}, "udf": null}',
            '2026-12-20 10:11:12.123456', '2026-12-20 10:11:12.654321',
            ARRAY['{"product_name": "shoe", "quantity": 1, "amount": 6540}'::jsonb, '{"product_name": "sock", "quantity": 2, "amount": 0}'::jsonb],
            '{"apple_pay": {"session": "x"}}', '\x00ff10deadbeef', 'on_session', '"scalar string"', 'null', 'first');
EXECUTE ins('pay_poc_2', 'poc_merchant', 'succeeded', 100, 'EUR', NULL,
            '2026-12-20 11:00:00', '2026-12-20 11:00:00.000001', NULL, NULL, NULL, NULL, '42', NULL, NULL);
EXECUTE ins('pay_poc_3', 'poc_merchant', 'processing', 250, 'USD', '{}',
            '2026-12-20 12:00:00.5', '2026-12-20 12:00:00.5', '{}', '[]', '\x', 'off_session', '[1, 2]', 'true', 'third');

\echo == 2 duplicate key
EXECUTE ins('pay_poc_1', 'poc_merchant', 'succeeded', 1, 'USD', NULL, now(), now(), NULL, NULL, NULL, NULL, NULL, NULL, NULL);
\echo == 3 null in a NOT NULL column
EXECUTE ins('pay_poc_9', 'poc_merchant', NULL, 1, 'USD', NULL, now(), now(), NULL, NULL, NULL, NULL, NULL, NULL, NULL);

\echo == 4 find by primary key
PREPARE by_pk(text, text) AS SELECT to_jsonb(t.*) FROM :"T" t WHERE payment_id = $1 AND merchant_id = $2;
EXECUTE by_pk('pay_poc_1', 'poc_merchant');
EXECUTE by_pk('pay_poc_2', 'poc_merchant');
EXECUTE by_pk('pay_missing', 'poc_merchant');

\echo == 5 filter on an enum parameter
PREPARE by_status(text, "IntentStatus") AS SELECT payment_id, status, currency FROM :"T" WHERE merchant_id = $1 AND status = $2 ORDER BY payment_id;
EXECUTE by_status('poc_merchant', 'succeeded');

\echo == 6 list of values, order, limit, offset
PREPARE by_list(text, "IntentStatus"[], bigint, bigint) AS
  SELECT payment_id, created_at FROM :"T" WHERE merchant_id = $1 AND status = ANY($2) ORDER BY created_at DESC LIMIT $3 OFFSET $4;
EXECUTE by_list('poc_merchant', '{requires_payment_method,succeeded,processing}', 2, 1);

\echo == 7 IS NULL and IS NOT NULL
SELECT payment_id FROM :"T" WHERE merchant_id = 'poc_merchant' AND metadata IS NULL ORDER BY 1;
SELECT payment_id FROM :"T" WHERE merchant_id = 'poc_merchant' AND frm_metadata IS NOT NULL ORDER BY 1;

\echo == 8 timestamp range
PREPARE by_time(text, timestamp, timestamp) AS SELECT payment_id FROM :"T" WHERE merchant_id = $1 AND created_at >= $2 AND created_at < $3 ORDER BY 1;
EXECUTE by_time('poc_merchant', '2026-12-20 10:11:12.123456', '2026-12-20 12:00:00.5');

\echo == 9 counts, including one that matches nothing
SELECT count(*) FROM :"T" WHERE merchant_id = 'poc_merchant';
SELECT count(*) FROM :"T" WHERE merchant_id = 'poc_merchant' AND status = 'failed';

\echo == 10 distinct and group by
SELECT DISTINCT currency FROM :"T" WHERE merchant_id = 'poc_merchant' ORDER BY 1;
SELECT status, count(*) FROM :"T" WHERE merchant_id = 'poc_merchant' GROUP BY status ORDER BY 1;

\echo == 11 update, returning the row
PREPARE upd(text, text, "IntentStatus", timestamp, jsonb) AS
  UPDATE :"T" SET status = $3, modified_at = $4, metadata = $5, attempt_count = 2, active_attempt_id = 'att_1'
  WHERE payment_id = $1 AND merchant_id = $2 RETURNING to_jsonb(:"T".*);
EXECUTE upd('pay_poc_1', 'poc_merchant', 'succeeded', '2026-12-20 10:12:00.000042', '{"order": {"id": "o1"}, "paid": true}');
EXECUTE by_pk('pay_poc_1', 'poc_merchant');
\echo == 12 update that matches nothing
EXECUTE upd('pay_missing', 'poc_merchant', 'failed', now(), NULL);
\echo == 13 update without returning: rows affected
UPDATE :"T" SET description = 'bulk' WHERE merchant_id = 'poc_merchant' AND status = 'succeeded';
\echo :ROW_COUNT
SELECT payment_id, description FROM :"T" WHERE merchant_id = 'poc_merchant' ORDER BY 1;

\echo == 14 delete, returning the row, then delete the rest
DELETE FROM :"T" WHERE payment_id = 'pay_poc_3' AND merchant_id = 'poc_merchant' RETURNING payment_id, status, tax_details, order_details;
DELETE FROM :"T" WHERE merchant_id = 'poc_merchant' AND status = 'succeeded';
\echo :ROW_COUNT
SELECT count(*) FROM :"T" WHERE merchant_id = 'poc_merchant';
