-- This file should undo anything in `up.sql`
ALTER TABLE refund DROP COLUMN IF EXISTS connector_request_reference_id;
