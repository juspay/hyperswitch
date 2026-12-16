ALTER TABLE merchant_account
    ADD COLUMN IF NOT EXISTS ip_restriction JSONB;

ALTER TABLE organization
    ADD COLUMN IF NOT EXISTS ip_restriction JSONB;
