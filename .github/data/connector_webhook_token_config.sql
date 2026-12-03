INSERT INTO configs (key, config)
VALUES ('connector_webhook_token', '{"mode":"migration"}')
ON CONFLICT (key) DO UPDATE SET config = EXCLUDED.config;
