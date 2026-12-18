-- This file should undo anything in `up.sql`
ALTER TABLE user_authentication_methods
    DROP COLUMN IF EXISTS owner_name,
    DROP COLUMN IF EXISTS config,
    DROP COLUMN IF EXISTS org_id;
