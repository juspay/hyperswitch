ALTER TABLE organization
    DROP COLUMN IF EXISTS ip_restriction;

ALTER TABLE merchant_account
    DROP COLUMN IF EXISTS ip_restriction;
