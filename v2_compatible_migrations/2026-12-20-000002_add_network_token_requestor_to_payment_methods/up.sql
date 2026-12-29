ALTER TABLE payment_methods ADD COLUMN IF NOT EXISTS network_token_requestor VARCHAR(64);
