-- `IF NOT EXISTS`: some environments already added `merchant_account.ip_restriction` out of band.
-- Shape: {"status": "enabled" | "shadow" | "disabled", "allowed_ips": ["203.0.113.10/32", "2001:db8::/64"]}
ALTER TABLE merchant_account
    ADD COLUMN IF NOT EXISTS ip_restriction JSONB;

ALTER TABLE organization
    ADD COLUMN IF NOT EXISTS ip_restriction JSONB;
