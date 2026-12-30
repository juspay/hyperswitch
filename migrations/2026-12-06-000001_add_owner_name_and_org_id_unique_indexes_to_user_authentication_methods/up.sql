-- Your SQL goes here
CREATE UNIQUE INDEX IF NOT EXISTS user_authentication_methods_owner_name_index ON user_authentication_methods (owner_name);

CREATE UNIQUE INDEX IF NOT EXISTS user_authentication_methods_org_id_index ON user_authentication_methods (org_id);
