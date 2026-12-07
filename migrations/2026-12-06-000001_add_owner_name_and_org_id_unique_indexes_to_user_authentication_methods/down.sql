-- This file should undo anything in `up.sql`
DROP INDEX IF EXISTS user_authentication_methods_org_id_index;

DROP INDEX IF EXISTS user_authentication_methods_owner_name_index;
