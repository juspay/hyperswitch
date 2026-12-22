# Lynq+ on Railway — built from this repository

`.github/workflows/lynq-router-image.yml` compiles the router once on GitHub and publishes
`ghcr.io/flagship-fintech/lynq-hyperswitch-router:<commit>`. Railway pulls it; it never compiles Rust.
Deploy a commit tag, not `latest`, so every release can be rolled back.

Everything Lynq-specific lives in `lynq/`, so merging `juspay/hyperswitch` never conflicts.
No prebuilt Hyperswitch image is used. Postgres and Redis stay Railway's managed templates.

| Service | Source | Port |
| --- | --- | --- |
| router | image above | 8080, public |
| scheduler | image above, `LYNQ_ROLE=scheduler` | 3000, private |
| control-center (dashboard) | this repo, `RAILWAY_DOCKERFILE_PATH=lynq/railway/control-center.Dockerfile` | 9000, public, sleeps when idle |
| web-sdk (card form) | this repo, `RAILWAY_DOCKERFILE_PATH=lynq/railway/web-sdk.Dockerfile` | 9050, public |

Forking the dashboard or SDK later: set `CONTROL_CENTER_REPO` / `CONTROL_CENTER_REF` or
`WEB_SDK_REPO` / `WEB_SDK_REF` on the service. No file changes.

The scheduler runs payment sync, refund sync and **outgoing webhook retries**. Without it a webhook
that fails once is never delivered again.

## Variables

Router and scheduler (use `${{Service.VAR}}` references, never pasted values):

| Variable | Value |
| --- | --- |
| `PGHOST` `PGPORT` `PGUSER` `PGPASSWORD` `PGDATABASE` | Postgres service; the entrypoint maps them to `ROUTER__*_DATABASE__*` |
| `ROUTER__REDIS__HOST` `__PORT` `__PRIMARY_PASSWORD` | Redis service |
| `ROUTER__SECRETS__ADMIN_API_KEY` `__JWT_SECRET` `__MASTER_ENC_KEY` | `MASTER_ENC_KEY` can never change: it encrypts connector credentials |
| `ROUTER__API_KEYS__HASH_KEY` | changing it invalidates every merchant API key |
| `ROUTER__USER_AUTH_METHODS__ENCRYPTION_KEY` `ROUTER__PAYMENT_METHOD_AUTH__PM_AUTH_KEY` | keep across deploys |
| `ROUTER__MULTITENANCY__TENANTS__PUBLIC__BASE_URL` | public router URL; payment links are built from it |
| `ROUTER__MULTITENANCY__TENANTS__PUBLIC__USER__CONTROL_CENTER_URL` `ROUTER__USER__BASE_URL` | dashboard URL |
| `ROUTER__PAYMENT_LINK__SDK_URL` | `https://<web-sdk>/web/lynq/v1/HyperLoader.js` |

Router only: pre-deploy command `/local/bin/entrypoint.sh migrate`, health check `/health`, timeout 300 s.

control-center: `default__endpoints__api_url`, `default__endpoints__sdk_url`, `default__features__email=false`.
web-sdk (build time): `ENV_BACKEND_URL` = router URL, `ENV_SDK_URL` = its own URL. Rebuild when either changes.

The entrypoint refuses to start on the public development secrets in `config/docker_compose.toml`.

## Upgrading

1. Back up Postgres. 2. Merge upstream into this branch. 3. Read new files in `migrations/` for `DROP` / `RENAME`.
4. Push, wait for the image, deploy the router (it migrates first), then the scheduler.
