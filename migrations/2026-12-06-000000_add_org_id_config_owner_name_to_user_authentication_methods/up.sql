-- Your SQL goes here
ALTER TABLE user_authentication_methods
    ADD COLUMN IF NOT EXISTS org_id VARCHAR(64),
    ADD COLUMN IF NOT EXISTS config BYTEA,
    ADD COLUMN IF NOT EXISTS owner_name VARCHAR(64);
