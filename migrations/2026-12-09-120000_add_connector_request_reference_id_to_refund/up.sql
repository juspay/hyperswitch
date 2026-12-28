-- Your SQL goes here
ALTER TABLE refund ADD COLUMN IF NOT EXISTS connector_request_reference_id VARCHAR(255);
