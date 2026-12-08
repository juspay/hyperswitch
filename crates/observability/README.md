# observability

The observability plane for Hyperswitch.

`observability` delivers caller-supplied alerts through the
[`notifier`](src/domain/notifier.rs) and evaluates CloudWatch metric rules, kept in config or in
the database, through Grafana. The evaluator compares an actual current sample with configured thresholds and uses
the existing notifier to send to the selected threshold's destination. It does not maintain an
alert lifecycle or infer recovery.

## Shape

The crate ships two ways, on the `drainer` model:

- **Standalone** — `cargo run -p observability`, its own `actix` `HttpServer`, released
  independently.
- **Embedded** — a library exposing an `actix` `Scope` the router can mount in-process.

Only the standalone path is wired up today. Mounting in the router is deliberately deferred; the
crate exposes `Scope` factories rather than raw handlers so both paths share one route definition
when that lands.

### Why the deployed name differs

The standalone deployment is **`hyperswitch-observability-plane`** — that is the name in ECR, in
the Helm chart and in ArgoCD. The crate is `observability`, without the suffix, and the difference
is deliberate rather than an oversight.

"Plane" is a deployment-topology word: a tier deployed and scaled apart from the data path. That
is true of the standalone binary and false of the embedded library, which runs inside the router's
process where there is no separate plane at all. The suffix therefore belongs to the artifact that
is one, and not to the crate that is both.

The binary keeps the crate's name, so the Dockerfile takes `BINARY=observability`.

## Versioning

`observability` has no version-specific API behavior. Its `v1` and `v2` features forward the
required feature selection to shared dependencies; `v1` is the default. A v2 build uses
`--no-default-features --features v2`. This is dependency configuration, not a second alert API.

## Configuration

Reads `config/observability.toml` by default; override with `-f <path>`. Every value can be
overridden by an environment variable prefixed `OBSERVABILITY__`, with `__` separating levels — so
`OBSERVABILITY__AUTH__INTERNAL_API_KEY` sets `auth.internal_api_key`.

Configuration is validated at boot and startup fails loudly on a missing internal API key, rather
than on the first request.

## Authentication

Alert routes are guarded by an internal API key supplied in the `X-Internal-Api-Key` header,
except the rule routes (`/alerts/rules`), which the dashboard calls: they take the user's JWT as
`Authorization: Bearer <JWT>` and ask Router whether it holds `MerchantAlertRead` (to read) or
`MerchantAlertWrite` (to change), the permissions of the `AlertsView` and `AlertsManage` groups.
The separate `/monitoring/grafana/auth` route has no service key: it requires a Router-validated
Control Center token and returns only a Grafana login. It is deliberately permitted to be exposed
publicly; its request body and Router response must never be logged or cached.

Auth is chosen **per route**, as a required argument to `services::server_wrap`, mirroring the
router's own idiom. A new route cannot silently skip authentication — omitting it is a compile
error, and `auth::NoAuth` is the explicit, greppable opt-out.

Health check endpoints are served from a separate unguarded scope, since probes do not carry
credentials.


One known ordering: actix runs a body extractor before the handler, and the guard runs inside the
handler, so a request whose JSON does not parse is answered `400` without its key being checked.
Accepted rather than fixed — the alternative is extracting raw bytes and deserializing by hand,
trading typed extraction for the concealment of a documented schema. `tests/notify.rs` asserts it so
it stays a recorded property.

`text`, `subject` and `body` are `Secret<String>`, so redaction is the type's job rather than a
hand-written `Debug` that someone has to remember to update when a field is added. Sizes still
reach the logs from the client, which emits `chars` per request.

## The API

Four delivery routes across two channels. **The path says where, the body says what** — the URL names the
channel and the destination, the body carries only content. Channel ids, recipient addresses and
credentials live in configuration, so a caller cannot address a channel that was not set up for it
and no credential travels on the wire.

Delivery, metric evaluation, alert rule and monitoring endpoints:

| Method | Path | Auth |
|---|---|---|
| `POST` | `/alerts/chat/notify/{destination}` | `X-Internal-Api-Key` |
| `POST` | `/alerts/chat/update/{destination}` | `X-Internal-Api-Key` |
| `POST` | `/alerts/chat/upload/{destination}` | `X-Internal-Api-Key` |
| `POST` | `/alerts/email/notify/{destination}` | `X-Internal-Api-Key` |
| `GET` | `/alerts/grafana/cloudwatch/evaluate` | `X-Internal-Api-Key`; never sends |
| `POST` | `/alerts/grafana/cloudwatch/notify` | `X-Internal-Api-Key`; evaluates and delivers |
| `GET`, `POST` | `/alerts/rules` | Router-validated Bearer JWT: `MerchantAlertRead` for `GET`, `MerchantAlertWrite` otherwise |
| `GET`, `PUT`, `DELETE` | `/alerts/rules/{id}` | Router-validated Bearer JWT: `MerchantAlertRead` for `GET`, `MerchantAlertWrite` otherwise |
| `GET` | `/alerts/grafana/loki/evaluate` | `X-Internal-Api-Key`; never sends |
| `POST` | `/alerts/grafana/loki/notify` | `X-Internal-Api-Key`; evaluates and delivers |
| `GET` | `/health` | none — liveness |
| `POST` | `/monitoring/grafana/auth` | Router-validated Control Center token in JSON body |
| `POST` | `/monitoring/grafana/session/{id}` | Router-validated Bearer token in Authorization header |

The scope is `/alerts` rather than `/observability`: it names the resource being posted, not the
service, so it stays correct as the crate widens past delivery.

```http
POST /alerts/chat/notify/{destination}
X-Internal-Api-Key: <key>

{ "text": "*3 merchants not converting*", "reply_to": "cmtk931s114h8c9mfodi4ou1s" }
→ 200 { "status": "delivered", "message_id": "cmtk931zk14lec9mf1svtd88t" }
```

A message about one alert names it with `alert`, and `text` becomes the body beneath its heading:

```http
POST /alerts/chat/notify/{destination}
X-Internal-Api-Key: <key>

{ "text": "SR fell to `42%` …",
  "reply_to": "<optional message_id>",
  "alert": { "state": "firing", "severity": "sev1", "title": "SR drop - connector (15m)", "region": "eu-west-1" } }
→ 200 { "status": "delivered", "message_id": "cmtk931zk14lec9mf1svtd88t" }
```

`state` is `firing`, `persistent` or `resolved`; `severity` is `sev1`, `sev2` or `sev3` and stays the
alert's own through its life; `region` is optional. The message is laid out here, not by the caller:

- heading `*🔴 [eu-west-1] SEV1 · SR drop - connector (15m)*` — `STILL FIRING` for `persistent`,
  `🟢 … RESOLVED` for `resolved`;
- `text` in one section block of an attachment coloured by severity (`resolved` is green), cut to
  the block's 3000-character limit;
- **no top-level `mrkdwn`.** Xyne's adapter reads that flag as "text only" and drops the attachment —
  rail and body — while still answering `ok: true`.

Without `alert` the message is `text` alone with markup on, exactly as before.

```http
POST /alerts/chat/update/{destination}
X-Internal-Api-Key: <key>

{ "message_id": "cmtk931zk14lec9mf1svtd88t", "text": "…",
  "alert": { "state": "firing", "severity": "sev1", "title": "SR drop - connector (15m)" },
  "resolved": true }
→ 200 { "status": "delivered", "message_id": "cmtk931zk14lec9mf1svtd88t" }
```

`update` replaces an earlier message's content, laid out by the same rules. `resolved: true` keeps the
heading `alert` describes and turns the rail green — how an alert's original message is marked once
it clears — and needs `alert`.

The request types reject unknown fields, so a caller must not send `alert` or call `update` until
this service is deployed with them.

```http
POST /alerts/chat/upload/{destination}
X-Internal-Api-Key: <key>
Content-Type: multipart/form-data

file=<required bytes>&filename=<optional override>&title=<optional>&comment=<optional>&reply_to=<optional message_id>
→ 200 { "status": "delivered", "file_id": "cmtmsn9c110b7s7g92e72zv1u" }
```

One file is accepted per call. Uploads use the provider's external three-call flow and can be shared
under the message named by `reply_to`; the upload itself returns a file id, not a message id. Bodies are capped by `chat.max_upload_bytes` (25 MiB by default). The multipart extractor buffers
an accepted file in memory, but accounts for the body as chunks arrive and rejects the chunk that
crosses the cap rather than first retaining an oversized body.

```http
POST /alerts/email/notify/{destination}
X-Internal-Api-Key: <key>

{ "subject": "3 merchants not converting", "body": "<pre>…</pre>" }
→ 200 { "status": "delivered" }
```

Keeping the destination in the path means it reaches access logs, metrics labels and tracing spans
without anyone parsing a body, so "which destination is failing" is answerable from the ops view.

`reply_to` takes a `message_id` from an earlier response and threads under it. It exists on chat
only; sending it to the email route is a `400`, not a silently dropped field, because a recovery
notice that quietly loses its link to the alert it clears is a bug nobody notices.

**Generic delivery routes do not render.** `text`, `subject` and `body` are delivered exactly as
they arrive, so the caller owns markup and escaping. The evaluator separately
renders `ChatBody::Alarm` and `ChatBody::RuleError` through one renderer and one asset,
`services/chat/assets/alert.txt`, using `format!(include_str!(...), named_variables...)`.
Values are passed as supplied, without custom escaping or a separate template engine.
A failed evaluation displays unavailable numeric values explicitly; it does not fabricate a sample. `body` is **HTML**, because both email backends in `external_services` hardcode an HTML
body and there is no plain-text path to reach.
**The caller writes the words.** `text`, `subject` and `body` are never reworded, so the caller owns
their markup and escaping. That is deliberate: the reference alerting service already writes a
summary in Slack `mrkdwn` for chat and a full per-alert list for email, and those are not the same
message. `body` is **HTML**, because both email backends in `external_services` hardcode an HTML
body and there is no plain-text path to reach. What a chat *alert* looks like — heading, marker,
rail — is laid out here from its `alert` fields; the provider client in `external_services` only
delivers it.

A single `POST /notify/{destination}` over a channel-tagged body was considered and rejected: the
destination already resolves the channel through configuration, so a tag in the body is a second
authority on the same fact and the two can disagree.

### The status code answers a different question from the body

**HTTP status says whether the notifier worked. `status` says whether the message arrived.**

A provider that refuses — for any reason, including `channel_not_found` or `token_revoked` — is a
`200` carrying `status: "refused"`. It was reached, it answered, and this service did its job. Only
a request we cannot act on, an unreachable provider, or our own fault is an error. So a `5xx` from
this service means it is genuinely broken, and an alert on `5xx` fires at no other time.

This is the line payments draws between a connector declining a transaction and a connector being
unreachable, and it is drawn by *what the provider said* rather than by whose fault it is. Whether a
bad channel id is our mistake or a merchant's depends on who owns the destination, and that moves
from a config file to a database row without a status code being able to move with it.

```http
→ 200 { "status": "refused", "error_code": "channel_not_found" }
→ 200 { "status": "refused", "error_code": "rate_limited", "retry_after_seconds": 30 }
```

`status` is **required** on every success response. A caller cannot deserialize one without
confronting whether the message arrived — the same trick `external_services` uses on the provider's
own `ok` field, and for the same reason: this shape's failure mode is a caller that reads `200` and
stops looking.

`error_code` is a stable snake_case code in the provider's vocabulary. It is never the `Display` of
an internal error, and it is not always the exact bytes the provider sent, since `external_services`
folds synonyms on the way in (`is_archived` arrives as `not_in_channel`). One condition always
yields one code.

The errors that remain are short:

| | Status | Code |
|---|---|---|
| Body did not parse | 400 | `IR_04` |
| Missing or wrong API key | 401 | `IR_01` |
| Unknown destination | 404 | `IR_02` |
| Provider unreachable, or its answer was outside its documented envelope | 502 | `HE_03` |
| We failed | 500 | `HE_00` |

One case is deliberately *not* an error: a provider that accepts the message without naming an id
returns `{"status": "delivered", "message_id": null}`. The alert went out, and only the ability to
thread under it was lost — reporting a failure there would invite a retry that posts it twice.

## Destinations

Configured under `chat.destinations.<id>` and `email.destinations.<id>`, resolved once at boot.

**Ids set from the environment arrive lowercased and cannot contain `__`.** The `config` crate
lowercases every environment key before splitting it, and `__` is the level separator, so
`OBSERVABILITY__CHAT__DESTINATIONS__SR_ALERTS__CHANNEL` sets
`chat.destinations.sr_alerts.channel` and there is no spelling that yields `SR_ALERTS`. The
service refuses to start on an id that would not survive the round trip, rather than failing to
match it at lookup time.

A chat destination is tagged `xyne`, `slack` or `log`. Xyne and Slack are one client differing in
base URL and credential, not two integrations. `log` accepts messages and delivers nothing, so the
whole path can be exercised before real credentials exist. It logs sizes and never the message,
since it writes to the same stream as everything else and an alert body carries merchant ids and
payment volumes.

Having **no** destinations is a warning, not a boot failure: a first deployment has none until
credentials exist, and refusing to start would make the service undeployable before them. A
destination that is configured but cannot be built *is* a boot failure, because dropping it would
leave the service answering "unknown destination" to something that is very much configured.

Email destinations share **one transport**, configured under `[email]` using
`external_services`' own settings, so the SES / SMTP / no-email selection and its validation are the
router's rather than a second copy. Unlike chat, where a destination *is* an endpoint with its own
credential, email is one transport and many addresses.

`NO_EMAIL_CLIENT` is the default and the off switch — a backend that sends nothing already is one,
so there is no separate "email enabled" flag. The transport is validated at boot only when
destinations exist, so a service with none does not need a verified sender to start, and a
destination with no address fails the boot rather than accepting alerts and sending them nowhere.

Two limits are inherited from `external_services::email`, both tracked separately: an email
destination holds one address, so reaching three people is three destinations, and the body must be
HTML. Related: `EmailError` has no refusal vocabulary — a rejected recipient, a throttle and an
unverified sender all arrive as one variant — so email only ever reports `delivered` or fails.
`status: "refused"` is reachable for chat and not yet for email.

## Grafana gateway authorization

Configure `[router] base_url` (or `OBSERVABILITY__ROUTER__BASE_URL`) with the Router origin
or public API base URL, such as `https://app.hyperswitch.io/api/`, to enable monitoring and alert
rule authorization.
The configured path is preserved; a trailing slash is optional. Public edge routing can supply
Router's required tenant header without forwarding a caller-provided tenant header from OP.
When Router is configured, `[router] tenant_id` is required. Set it to the Router's tenant,
such as `public`, or supply `OBSERVABILITY__ROUTER__TENANT_ID=public`.
The settings loader passes this value to the Router client, which sends it as `x-tenant-id`
on every Router request, including internal cluster calls. A missing tenant ID fails settings
loading. Invalid HTTP header values prevent the Router client from starting.
Incoming tenant headers are never forwarded.
Router configuration is optional for deployments that use neither monitoring nor the alert rule
APIs; without it, monitoring and alert rule requests fail closed with 503.
A v2 build rejects a configured Router integration and does not register monitoring routes; its
alert rule routes are registered but always answer 503.
For rollback, remove public gateway routing or remove Router configuration and restart.
Verify cross-namespace connectivity and the exact Control Center host's `grafana_token` cookie
in sandbox before enabling Grafana traffic.

The gateway POSTs `{ "token": "<login_token>" }` (never a URL parameter). Observability calls
Router `POST /user/internal/authorize` with the hard-coded `MerchantMonitoringRead` permission,
then `GET /user` with **the same token**. For the user lookup, only Authorization is populated with that token;
Router must run with `force_cookies=false`. No browser cookie, identity, role or tenant header
is forwarded. Router's StatusOk is an empty HTTP 200 and `/user` supplies the current
active user's email. The response is only `{ "grafana_login": "cc_<sha256(email)>" }`, where
SHA-256 uses the exact bytes Router returned. This is a namespaced Grafana username, **not**
Router's canonical `user_id`; it is deterministic, not an email privacy mechanism. Changing the
email would create a new Grafana login.

Missing/malformed Bearer headers and Router 401 return 401. Token validity is left to Router,
without a local JWT shape or length check. The auth endpoint uses Actix's default JSON extractor:
malformed JSON returns 400 and oversized bodies use its default limit/status. Router's permission denial returns
403; all transport failures, malformed responses, and unexpected Router statuses return 503.
Router can currently return a 5xx for an inactive user lookup; this maps to 503 but still denies
access. Both monitoring handlers use the shared `server_wrap` request/auth/error pipeline. Core returns
`ApplicationResponse::JsonWithHeaders` for the session; the wrapper renders its status and
cookie centrally. Header extraction lives in `auth`, following Router's
Bearer helper pattern. Authorization remains in core because it requires asynchronous Router
calls; `NoAuth` explicitly means there is no additional internal API-key gate.
The **gateway must add `Cache-Control: no-store` to every response** from both monitoring
endpoints, including 4xx/5xx, malformed-body rejections, and gateway-generated errors. Disable
any authorization-response caching at the gateway as well. The application does not set cache
headers; direct service callers do not receive this policy. This gateway configuration is a
rollout requirement, not implemented by this application PR. No credential, email or login is logged.
The gateway must remove browser-supplied auth-proxy headers, inject only `grafana_login` as
`X-WEBAUTH-USER`, strip the Control Center token before Grafana, and fail closed on non-200 or
malformed response. No Grafana service-account token goes to the frontend. This route is allowed
to be public without a separate service key by the agreed temporary integration contract; rate
limit and monitor it at the gateway/ingress. The existing operational Grafana still needs its
Auth Proxy whitelist and data-source access reviewed before rollout.

### Grafana embed destinations

Configure an ID-to-URL map, following the chat destination pattern. Use underscore-separated IDs
such as `payment_logs` and `payment_overview`:

```toml
[monitoring.destinations]
payment_logs = "https://cc.example/api/observability-plane/grafana/explore?orgId=1"
payment_overview = "https://cc.example/api/observability-plane/grafana/d/dashboard_uid/overview?kiosk"
```

Environment override:
`OBSERVABILITY__MONITORING__DESTINATIONS__PAYMENT_LOGS=https://cc.example/api/observability-plane/grafana/explore?orgId=1`

The map defaults to empty. IDs use the same lowercase/non-empty/no-double-underscore rules as
chat destinations. URLs are parsed as `Url`; query parameters are preserved. Deployment owners
must use the same HTTPS CC host and `/api/observability-plane/grafana` proxy path so the session
cookie applies. These are trusted configuration values, never URLs supplied by the caller.
This service does not discover dashboards or generate Grafana Explore state: configure the
complete embed URL for each target.

### Browser session bootstrap

The frontend calls `POST {cc_url}/api/observability-plane/monitoring/grafana/session/{id}` (for example
`payment_logs`) with no request body and
`Authorization: Bearer <JWT>`. Ingress strips `/api/observability-plane`; the application route
is `/monitoring/grafana/session/{id}`. It uses the same permission and active-user validation as the
identity endpoint, then returns 200 JSON and the following cookie (the gateway adds `Cache-Control: no-store`):

```http
Set-Cookie: grafana_token=<JWT>; Path=/api/observability-plane/grafana; Secure; HttpOnly; SameSite=Strict
```

The success body is:

```json
{"embed_url":"https://cc.example/api/observability-plane/grafana/explore?orgId=1"}
```

Authorization is performed before looking up the ID. Unknown IDs (including an empty destination
map) return 404 without setting a cookie or exposing configured IDs/URLs. The old path without
an ID no longer creates a session; GET is not supported.

This is a distinct, host-only session cookie (no Domain, Expires or Max-Age), not a replacement
for Control Center's `login_token`. The browser sends it to
`{cc_url}/api/observability-plane/grafana/...`, including the bare Grafana path. Router still
enforces token expiry/logout. Cookie Path is delivery scoping, not an access-control boundary.
The gateway must read `grafana_token`, submit it to the auth endpoint **on every protected request**,
and strip it before proxying to Grafana. An existing cookie is not cleared or replaced on failed
bootstrap; it cannot grant access without fresh Router authorization. Request-body tokens and
cookies are not accepted by the session endpoint, only a single Authorization Bearer header.
No permissive CORS configuration is added. The cookie is usable only on the same CC host over HTTPS.

Router calls use a dedicated reusable HTTP client, not the generic microservice executor. Only
HTTP 200 is accepted, redirects are disabled, each call has a three-second timeout, and success
bodies are bounded to 64 KiB. The client uses the existing `[proxy]` HTTP/HTTPS URLs and
`bypass_proxy_hosts`, including for public Router origins in clusters without direct internet
access. When no proxy URL is configured, transport stays direct instead of inheriting environment
proxies. Verify the public Router host is allowed by the proxy before deployment.
No upstream error body is retained or logged. The client does not independently decode or validate
the JWT.

## Metric alerts

`[alert]` defaults to empty settings: omitting it means no metric requests or notifications.
When rules are configured, provide Grafana connection settings, a metric-source-to-UID registry
and `rules` as a JSON string, or keep the rules in the database instead (see
[Rules from the database](#rules-from-the-database)). See `config/observability.toml`; environment overrides use the
`OBSERVABILITY__ALERT__` prefix. Each datasource value contains only `uid`; its map key identifies
the metric source. Each threshold's `destination` is an existing chat notifier ID, not a channel ID
or a second severity mapping. Invalid rule structure or destinations fail startup; query
errors are reported per rule when evaluated.

- `POST /alerts/grafana/cloudwatch/notify` evaluates and delivers;
  `GET /alerts/grafana/cloudwatch/evaluate` never sends.
  `POST /alerts/grafana/loki/notify` and `GET /alerts/grafana/loki/evaluate` do the same for
  `grafana_loki` rules. Each route evaluates only its own datasource's rules.
  All require the existing `X-Internal-Api-Key` authentication.
- CloudWatch alerts use simple text containing the rule, metric/value, threshold, severity, evaluation time and period. ALARM messages also include the UTC query range and actual returned timestamp/value datapoints in chronological order. Exactly one point is marked `SELECTED / BREACHING`; all other returned points are `CONTEXT / NOT EVALUATED` and do not affect the result. RULE ERROR messages mark the range and datapoints unavailable rather than inventing values or missing slots.
  Loki messages use a similar layout with the rule context and the alert instance's labels in place
  of the metric details; the LogQL query is not included.
  Banner colors, attachment blocks and decorative templates are deferred.
- Each CloudWatch rule compares its configured statistic's newest complete sample within a
  five-minute window. A longer metric period uses one complete period. Critical takes priority over
  warning, then info.
  Every breached evaluation sends ALARM, including repeated evaluations of the same breach.
- Successful empty/all-null windows report `level: "nodata"` without sending (Loki counts them as 0,
  see below); actual query/auth/timeout/response failures report an error and send RULE ERROR to
  that rule's highest-priority configured threshold destination. Delivery failures remain in the
  report; later rules continue.
- There is no stored lifecycle, previous-window recomputation, M-of-N, missing-slot filling or
  automatic RESOLVED. The five-minute lookback is not a consecutive-missing timer or a promise
  to deliver every transient breach between polls.
- `end_offset_seconds` retains its timestamp-cutoff semantics: period 60/offset 180 at 10:08 selects
  periods through the one starting 10:05, ending 10:06; it does not wait a further 180 seconds after
  that period completes. Message times use the captured shared UTC clock and display as
  the native datetime representation followed by `UTC` (including fractional seconds when present).
- CloudWatch notifications retain the original multiline text layout: severity/state/time,
  description, metric details, per-line dimensions, condition, latest value and definition ID.
  State is the current `ALARM`, not a fabricated transition; evaluation is one actual datapoint.
  Missing data is `NoData` with no notification, and the removed classification field is not
  rendered.

Rule JSON is unversioned and uses `datasource: "grafana_cloudwatch"`. Remove the old version,
classification, evaluation-period/datapoint/missing-slot fields and global `[evaluator.destinations]`.
Migrate the previous `[evaluator]` configuration section and `OBSERVABILITY__EVALUATOR__` environment
variables to `[alert]` and `OBSERVABILITY__ALERT__`; remove the redundant `provider`/`datasource`
fields from registry values. No legacy configuration aliases are provided.
The Grafana plugin wire type remains `cloudwatch`. Update the infrastructure CronJob URL from
`/alerts/cloudwatch/notify` to `/alerts/grafana/cloudwatch/notify` in coordination with service rollout;
there is no old-route alias. Rules kept in the database use their own versioned JSON, which converts
to this shape (below). No evaluation state is persisted.

### Loki application alerts

A `grafana_loki` rule holds the `region` named in its alert heading, a LogQL metric `expr`, its bucket `period` in seconds, optional
`end_offset_seconds` (default 60) and optional `context` lines shown in the message (for example
`Service`, `Flow`, `Route`, `Error code`). Each run sends one Grafana instant query at the end of
the newest complete period, so write the range selector to match `period`, for example
`sum(count_over_time({app="router"} |= "error" [1m]))` with `period: 60`. With the default offset a
run at 10:34:20 queries the minute 10:33 to 10:34. Loki stamps the value at the end of the period;
the provider restamps it at the period start, as for CloudWatch. Each returned series is a separate
alert instance: it is checked against the thresholds on its own and a breaching instance sends its
own ALARM titled with its labels, for example `Router 5xx (flow=PaymentsConfirm)`. Group only by
bounded labels, for example `sum by (app, flow) (...)`; every breaching label set sends a message
every minute, so a high-cardinality label such as `merchant_id` floods the channel (cap it with
`topk` in the query). Loki returns no series for a minute without matching logs; that counts as one
unlabelled instance with value 0. Logs that reach Loki after the query run are not counted; raise
`end_offset_seconds` if the scheduler fires right on the minute. Query failures send RULE ERROR
exactly as for CloudWatch. For one alert per distinct application error, group by the error itself
and cap it, for example `topk(30, sum by (extra_error) (count_over_time({app="router"} | json |
level="ERROR" | extra_error != "" [1m])))`. A label value longer than 60 characters or spanning
lines stays out of the title and is shown in full under `Labels`.

Rule JSON is unversioned and uses `datasource: "grafana_cloudwatch"` or `"grafana_loki"`. Remove the
old version, classification, evaluation-period/datapoint/missing-slot fields and global
`[evaluator.destinations]`. Migrate the previous `[evaluator]` configuration section and
`OBSERVABILITY__EVALUATOR__` environment variables to `[alert]` and `OBSERVABILITY__ALERT__`; remove
the redundant `provider`/`datasource` fields from registry values. No legacy configuration aliases
are provided. The Grafana plugin wire type remains `cloudwatch`. Update the infrastructure CronJob
URL from `/alerts/cloudwatch/notify` to `/alerts/grafana/cloudwatch/notify` in coordination with
service rollout; there is no old-route alias. Separate JSONB table consumers need their own storage
conversion before integration. This evaluator adds no database migration or persisted evaluation
state.

An external scheduler must call the notify endpoint every minute; the server has no built-in polling
loop. GET is dry-run only. HTTP 200 does not prove delivery: inspect each rule's status, level,
delivery result and error fields. A rule returns one entry per alert instance with the same `id` and
the instance's `labels` (CloudWatch entries carry the metric's dimensions). Rules run concurrently,
responses retain configured order, and one rule's query or delivery failure does not cancel
independent rules.

### Rules from the database

`rule_source` picks where the evaluator reads rules from. Exactly one source is used.

- `config` (the default) reads `rules` above. Nothing changes for a deployment that does not set it.
- `database` reads the `alert_rules` table, managed through the APIs below. `rules` must then be
  empty, and `grafana` must be configured even before any rule exists; startup fails otherwise.

| Method | Path | |
|---|---|---|
| `GET` | `/alerts/rules` | every rule, by id |
| `POST` | `/alerts/rules` | create; a `400` names the failing field, or says the `id` is already in use |
| `GET` | `/alerts/rules/{id}` | one rule; `404` if there is none |
| `PUT` | `/alerts/rules/{id}` | replace; `404` if there is none, and a `400` names the failing field |
| `DELETE` | `/alerts/rules/{id}` | delete; `404` if there is none. To pause a rule, `PUT` it with `"status": "inactive"` |

`alerts_configuration` takes the evaluator's shape, the same JSON as a config rule's `config`, with
no versions. It is stored with a `version` on the configuration, on its query and on its
thresholds, so the stored format can change without changing the API
(`common_types::alert_rules::stored`):

```http
POST /alerts/rules
Authorization: Bearer <JWT>
Content-Type: application/json

{
  "id": "rds-writer-cpu",
  "name": "RDS writer CPU",
  "status": "active",
  "alerts_configuration": {
    "interval_seconds": 60,
    "query": {
      "datasource": "grafana_cloudwatch",
      "region": "us-east-1",
      "namespace": "AWS/RDS",
      "metric_name": "CPUUtilization",
      "dimensions": { "DBClusterIdentifier": "hyperswitchdb-cluster", "Role": "WRITER" },
      "statistic": "Average",
      "period": 60,
      "end_offset_seconds": 180
    },
    "thresholds": {
      "severities": {
        "critical": {
          "threshold": 80.0,
          "comparison_operator": "GreaterThanOrEqualToThreshold",
          "description": "RDS writer CPU above 80%.",
          "destination": "infra_oncall"
        }
      }
    }
  }
}
```

A `PUT /alerts/rules/{id}` body is the same without `id`. `dimensions` and `end_offset_seconds` may be left out (`{}` and `180`). `interval_seconds` is any
whole number of minutes up to a day. Besides its own checks, a rule must name chat destinations and
a datasource this deployment has configured. The APIs work whatever `rule_source` is, so rules can
be loaded before switching.

Scheduling applies to database rules only; config rules run on every tick.

- A created, updated or reactivated rule is due on the next tick.
- `POST /alerts/grafana/cloudwatch/notify` runs the active rules whose `next_run_at` has passed. Each
  is claimed first: its `next_run_at` moves to the start of the current minute plus
  `interval_seconds`, only if nobody moved it since it was read, so two replicas or overlapping ticks
  never run a rule twice. Counting from the start of the minute keeps a one-minute rule on every tick
  when the scheduler fires a few seconds late.
- A failed evaluation sends RULE ERROR and waits for the next interval. Missed ticks are not caught
  up.
- `GET /alerts/grafana/cloudwatch/evaluate` runs every active rule and moves nothing.

To switch a deployment to the database without an alerting gap: deploy with `rule_source` unset and
`[router]` configured, load the rules with `POST /alerts/rules` using the JWT of a user whose role
has `AlertsManage`, then set `OBSERVABILITY__ALERT__RULE_SOURCE=database`, clear
`OBSERVABILITY__ALERT__RULES` and roll out.

## Layout

```
routes/         authenticated request handlers
core/           request orchestration, including alert_evaluation/grafana_{cloudwatch,loki} execution
domain_models/  typed configuration conversions and evaluation results
domain/         existing notifier traits and delivery outcomes
services/chat/  evaluator notification text assets
```

`domain` holds no HTTP. Metric transport lives in `external_services::metrics_provider`.
The `MetricsProvider` trait uses provider-specific associated query, request, response and error
types to build requests, fetch metrics and handle typed responses. CloudWatch and Loki request
models live in `external_services/src/metrics_provider/grafana/{cloudwatch,loki}.rs`; `grafana.rs`
holds the shared HTTP transport, response handling and frame parsing. The evaluator consumes
normalized real metric points, not Grafana wire frames.
