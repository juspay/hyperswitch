// Script side of the SQLite recorder. k6 stays unmodified: records leave through its
// console output, which recorder/k6.go reads, and admission waits use its gRPC client.
import encoding from "k6/encoding";
import exec from "k6/execution";
import grpc from "k6/net/grpc";
import { serverLatency } from "./server-latency.mjs";

if (__ENV.SQLITE_RECORDER_REQUIRED && !__ENV.SQLITE_RECORDER_ACTIVE) throw new Error("Use the load command with a current k6-sqlite binary; rebuild it with recorder/build.sh");

const admission = __ENV.SQLITE_RECORDER_ADMISSION_ADDRESSES ? new grpc.Client() : null;
if (admission) admission.load([__ENV.SQLITE_RECORDER_ADMISSION_PROTO.replace(/\/[^/]+$/, "")], "admission.proto");
let connected = false;
let attempts = 0;
const pending = new Map();

const send = (kind, record) => console.log(`@sqlite-recorder/${encoding.b64encode(JSON.stringify({ kind, record }), "rawstd")}.`);
const text = (body, key) => (typeof body?.[key] === "string" && body[key] !== "" ? body[key] : undefined);

function begin(flow_id, merchant_id, operation, method, url, customer_id, merchant_reference_id, payment_id, amount, started, requested_connector, selected_connector_account) {
  const payment = ["payment_create", "payment_confirm", "baseline_create", "baseline_confirm", "baseline_poll"].includes(operation);
  if (payment) {
    const id = /\/payments\/([^/?]*)/.exec(url);
    if (id) payment_id = id[1] || payment_id;
    else if (operation === "payment_create" || operation === "baseline_create") payment_id = null;
  }
  // Unique across VUs without a round trip, and an exact integer for SQLite.
  const attempt_id = __VU * 2 ** 32 + ++attempts;
  const entity_type = operation === "customer_create" ? "customer" : payment ? "payment" : null;
  const role = operation.startsWith("baseline_") ? "baseline" : "measured";
  pending.set(attempt_id, { operation, entity_type, role, started });
  send("begin", { attempt_id, flow_id, merchant_id, operation, role,
    observed_at: started, method, url, customer_id, merchant_reference_id, payment_id, amount,
    requested_connector: requested_connector || null, selected_connector_account: selected_connector_account || null,
    latency_ms: started, entity_type });
  return attempt_id;
}

// Sends only what the response adds; the recorder merges it into the record from begin.
function complete(attempt_id, response, transportError) {
  const attempt = pending.get(attempt_id);
  if (!attempt) throw new Error(`unknown HTTP attempt ${attempt_id}`);
  pending.delete(attempt_id);
  const { operation, entity_type, role, started } = attempt;
  const observed_at = Date.now();
  const record = { attempt_id, observed_at, latency_ms: observed_at - started };
  let body = null;
  if (response) {
    record.api_status_code = response.status;
    record.latency_ms = response.timings.duration;
    const headers = response.headers;
    record.server_latency_ms = serverLatency({ "x-hs-latency": headers["X-Hs-Latency"] }) ?? undefined;
    record.request_id = headers["X-Request-Id"] ?? headers["Request-Id"] ?? headers["Request_id"];
    const failed = response.status < 200 || response.status >= 300;
    let malformed = false;
    // The recorder replaces anything above 64 KiB with a marker, so send no more than that.
    if (failed && response.body) record.error_body = response.body.slice(0, 65537);
    if (response.body && (entity_type || failed)) {
      try { body = response.json(); } catch (_) { malformed = true; }
      if (!body || typeof body !== "object" || Array.isArray(body)) body = null;
    }
    if (operation === "payment_confirm" || operation === "baseline_confirm") {
      record.connector = text(body, "connector");
      record.merchant_connector_id = text(body, "merchant_connector_id");
    }
    if (failed) record.message = text(body?.error, "message") || text(body, "error") || text(body, "message") || response.error
      || (malformed ? "non_json_error_response" : `HTTP ${response.status}`);
    else if (malformed) record.message = "invalid_json_response";
  }
  if (transportError) record.message = transportError;
  else if (!response) record.message = "no_http_response";
  if (entity_type === "customer") {
    record.customer_id = text(body, "id") || text(body, "customer_id");
    record.merchant_reference_id = text(body, "merchant_reference_id");
  } else if (entity_type === "payment") {
    record.payment_id = text(body, "payment_id");
    record.customer_id = text(body, "customer_id");
    record.status = text(body, "status");
    if (Number.isSafeInteger(body?.amount)) record.amount = body.amount;
  }
  send("finish", record);
  return { entity_type, role, customer_id: record.customer_id, payment_id: record.payment_id, request_id: record.request_id ?? null };
}

// Blocks until the controller admits this flow; a true result must be paired with leave.
function enter(flow) {
  if (!connected) {
    const addresses = __ENV.SQLITE_RECORDER_ADMISSION_ADDRESSES.split(",");
    try { admission.connect(addresses[__VU % addresses.length], { plaintext: true }); } catch (error) {
      exec.test.abort(`SQLite recorder admission failed: ${error.message || error}`);
    }
    connected = true;
  }
  const { status, error } = admission.invoke("loadtest.Admission/Enter", {}, {
    metadata: { flow, authorization: `Bearer ${__ENV.SQLITE_RECORDER_CONTROL_TOKEN}` }, timeout: "8760h" });
  if (status === grpc.StatusOK) return true;
  if (status === grpc.StatusAborted) exec.test.abort("console active load duration completed");
  if (status !== grpc.StatusCanceled) exec.test.abort(`SQLite recorder admission failed: ${error?.message || status}`);
  return false;
}

export default { connectorAttribution: 1, begin, complete, enter, leave: () => send("leave") };
