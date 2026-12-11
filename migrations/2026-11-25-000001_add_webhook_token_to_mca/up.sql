-- Your SQL goes here
ALTER TABLE merchant_connector_account
    ADD COLUMN IF NOT EXISTS webhook_token BYTEA DEFAULT NULL;
