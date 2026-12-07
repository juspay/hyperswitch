# Running the load-test stack on Kubernetes

How to bring up Hyperswitch, its monitoring and the Testbench console with the
`hyperswitch-helm` charts, then run a test. Written from the AWS sandbox
(3-node k3s, RDS PostgreSQL, ElastiCache Redis); the same steps apply to any cluster.

Charts live in the `hyperswitch-helm` repository under `charts/`. Replace every
`<placeholder>` and keep secrets in a values file you do not commit.

## 1. Hyperswitch

Chart: `charts/hyperswitch-app`, release `hypers-v1`, namespace `hyperswitch`.

Services the load tests need:

| Service | Image | Notes |
|---|---|---|
| Router | `juspaydotin/hyperswitch-router:<release>` | Payments API |
| PM service | `juspaydotin/hyperswitch-modular-pm:<release>` | Must be this image; the Router image has no `/v2` routes |
| Card vault | `juspaydotin/hyperswitch-card-vault:v0.9.0` | Plus its own small Postgres |
| Connector service (UCS) | `juspaydotin/hyperswitch-prism:<release>` | Needed for Worldpay RAFT |
| Superposition | `ghcr.io/juspay/superposition` | Seeded by the chart |
| PostgreSQL | external (RDS) or in-cluster | One database for Router and PM service |
| Redis | external (ElastiCache) or in-cluster | |

The scheduler (consumer and producer), drainer, Kafka, ClickHouse, Mailhog,
Vector and the encryption service are not needed. Turn the scheduler off: each
service opens its own database pools, and a small database runs out of connections.

Values to set:

```yaml
services:
  router: {imageRegistry: docker.io, version: "<release>"}
paymentMethodModular: {enabled: true}
superposition: {enabled: true}
superpositionDB: {enable: true, migration: {enable: true}}
superpositionFallback: {enabled: true, source: fetch}
hyperswitch-card-vault: {enabled: true, serviceMonitor: {enabled: true}}
hyperswitch-ucs: {enabled: true, serviceMonitor: {enabled: true}}
postgresql: {enabled: false}
externalPostgresql:
  enabled: true
  primary: {host: <db-host>, auth: {username: <user>, password: <password>, database: <database>}}
redis: {enabled: false}
externalRedis: {enabled: true, host: <redis-host>, port: 6379}
server:
  configs:
    log:
      telemetry:
        metrics_enabled: true
        otel_exporter_otlp_endpoint: http://hs-monitoring-opentelemetry-collector.monitoring.svc.cluster.local:4317
```

The chart ships `charts/hyperswitch-app/values-loadtest.yaml`, which turns the
scheduler off (`services.consumer.enabled` and `services.producer.enabled`) along
with Kafka, ClickHouse, Mailhog and Vector. Pass it before your own values:

```bash
helm upgrade --install hypers-v1 charts/hyperswitch-app -n hyperswitch --create-namespace \
  -f charts/hyperswitch-app/values-loadtest.yaml -f app-values.yaml
```

### What `values-loadtest.yaml` sets

`charts/hyperswitch-app/values-loadtest.yaml` carries everything the sandbox needed beyond the defaults:

- **Scheduler off:** `services.consumer.enabled` and `services.producer.enabled` are false.
- **PM service:** the `juspaydotin/hyperswitch-modular-pm` image, routes under `/v2`, and health probes on `/v2/health`.
- **Schema:** `initDB.migration.v2Compatible: true` applies the v2-compatible migrations the PM service needs. The breaking `v2_migrations` are never applied.
- **Proxy off:** the default proxy URLs are placeholders, and calls to the card vault fail through them.
- **Internal authentication:** enabled for Router and the PM service, with one shared key. Replace the placeholder key.
- **Database pools:** Router 5, PM service 3. Every service opens four pools of that size; a `db.t4g.micro` allows 79 connections in total.
- **Rollouts:** Router and the PM service replace their pod instead of overlapping, so a restart cannot exhaust connections.

The chart itself now points Router and the PM service at each other whenever
`paymentMethodModular.enabled` is true, so those addresses need no values.

### Still done by hand

- **Reconciliation access:** grant the console's read-only database user `SELECT` on `payment_intent`.
- **Connector service routing:** see the two Router configs under "Running a test".

Check: `GET /health` on Router and `GET /v2/health` on the PM service return 200.

## 2. Monitoring

Chart: `charts/hyperswitch-monitoring`, release `hs-monitoring`, namespace `monitoring`.
It installs Grafana, VictoriaMetrics, an OpenTelemetry collector and exporters for
PostgreSQL, Redis and nodes.

```bash
helm upgrade --install hs-monitoring charts/hyperswitch-monitoring -n monitoring --create-namespace -f monitoring-values.yaml
```

Dashboards are ConfigMaps labelled `grafana_dashboard=1`; Grafana's sidecar loads
them, so they survive restarts:

| Dashboard | Shows |
|---|---|
| Hyperswitch Overview | Requests, latency, 5xx, connector latency, DB and Redis from the app and from RDS / ElastiCache |
| Hyperswitch App Health | Per-route rates and latency |
| Hyperswitch Redis & Database Latency | Query and command timings |
| Kubernetes Pod Resource Usage | CPU and memory per pod |

To reach Grafana, port-forward `svc/hs-monitoring-grafana` (port 80) or expose it
behind your ingress. The admin login is in the `hs-monitoring-grafana` secret.

Check: open Hyperswitch Overview during a run; every panel should have data.

## 3. Testbench console

Chart: `charts/hyperswitch-perf-console`, release `perf`, namespace `hyperswitch-perf`.

Build the image from the Hyperswitch repository root:

```bash
docker build -f loadtest/console/Dockerfile -t <registry>/hyperswitch-perf-console:<tag> .
```

Values to set:

```yaml
image: {repository: <registry>/hyperswitch-perf-console, tag: <tag>}
hyperswitch:
  releaseName: hypers-v1
  namespace: hyperswitch
  database: {host: <db-host>, name: <database>, user: <read-only-user>, sslMode: require}
admin: {username: admin}
secrets:
  adminPasswordHash: <output of scripts/password.mjs>
  routerAdminApiKey: <router admin api key>
  superpositionToken: <superposition token>
  pgPassword: <read-only user's password>
  grafanaToken: <Grafana Viewer service-account token>
console:
  origin: <the URL people open, e.g. https://perf.example.com>
  grafanaEmbedOrigin: <public URL of the Grafana embed port; not needed with an ingress grafanaHost>
seedConfig:
  fixtures:
    superposition: {organization_id: <seeded org id>, workspace_id: <seeded workspace>}
grafana:
  url: http://hs-monitoring-grafana.monitoring.svc.cluster.local
```

```bash
helm upgrade --install perf charts/hyperswitch-perf-console -n hyperswitch-perf --create-namespace -f console-values.yaml
```

After the first login, open Settings and confirm:

- **Connections:** Router, PM service (ending in `/v2`) and Superposition all show healthy.
- **Superposition:** organisation and workspace match the seeded ones (set them
  with `seedConfig` above on a first install). The wait after applying
  configurations defaults to 30 seconds.
- **Grafana:** add the panels you want to embed. Create a Viewer token in Grafana
  if the saved one is rejected.

Login is refused when `console.origin` does not match the address in the browser.

Without an ingress, expose the console on fixed node ports:

```yaml
service: {type: NodePort, nodePort: 30174, grafanaNodePort: 30176}
console:
  origin: http://<node-ip>:30174
  grafanaEmbedOrigin: http://<node-ip>:30176
```

## 4. Running a test

1. **Scenarios:** start from a default (Steady load, Ramped load, DB failover) or
   create your own: load shape, flow mix and connectors.
2. **Fixtures:** pick the scenario and create fixtures. For real connectors, enter
   their credentials here. Network token fields come pre-filled with test values.
   Optionally choose which Grafana panels show for runs on this fixture set.
3. **Performance:** run a smoke test first, then start the load.
4. **Results:** check the cards and Run evidence, then reconcile against the database.

If a real connector declines everything, read the stored account back with
`GET /account/<merchant_id>/connectors/<merchant_connector_id>` and check the
masked key lengths match what you entered. Updating the account with the right
keys fixes it without recreating the fixtures.

Connectors that run through the connector service (Worldpay RAFT) need two Router
configs, created with the admin API (`POST /configs/`):

- `ucs_enabled` = `true`
- `ucs_rollout_config_<organization_id>_<merchant_id>` =
  `{"rollout_percent":1,"execution_mode":"primary"}` for each fixture merchant
