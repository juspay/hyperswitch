#!/usr/bin/env node
import {normalizeConnectorPlan} from '../../console/src/connector-config.mjs';
import {normalizePaymentFlows,assertSupportedPaymentFlows} from '../../console/src/payment-flows.mjs';
import {requireSupportedEnvironment} from '../../console/src/environments.mjs';
import { mkdir, readFile, writeFile, rename, access, unlink } from "node:fs/promises";
import { createHash, randomUUID } from "node:crypto";
import { spawn } from "node:child_process";
import { fileURLToPath, pathToFileURL } from "node:url";
import path from "node:path";
import { DatabaseSync } from "node:sqlite";
import { loadConfig, provision, setFixtureRecorder } from "./provision-merchants.mjs";
import { FixtureRecorder } from "./sqlite.mjs";
import { configureSuperposition } from "./superposition.mjs";
import { reconcile } from "./reconcile.mjs";

const root = path.dirname(fileURLToPath(import.meta.url));
const digest = (text) => createHash("sha256").update(text).digest("hex");
async function atomicJson(file,value) {
  await writeFile(`${file}.tmp`,JSON.stringify(value,null,2),{ mode: 0o600 });
  await rename(`${file}.tmp`,file);
}

export async function fixtures(configPath,output,{onProgress=async()=>{},connectorAccounts=null}={}) {
  const cfg = loadConfig(configPath);
  if(connectorAccounts)cfg.connectors=connectorAccounts;
  output = path.resolve(output);
  await mkdir(output,{ recursive: true, mode: 0o700 });
  const manifestFile = path.join(output,"manifest.json");
  cfg.output = path.join(output,"merchants.json");
  const identity = digest(JSON.stringify({ router:cfg.router,prefix:cfg.merchant_id_prefix,count:cfg.merchant_count,organization:cfg.organization_id,connector:cfg.connectors?.map(c=>c.connector_name).sort()||cfg.connectorAccounts?.map(c=>c.connector).sort()||cfg.connector }));
  let previous;
  try { previous = JSON.parse(await readFile(manifestFile,"utf8")); } catch (error) { if (error.code !== "ENOENT") throw error; }
  if (previous && previous.identity !== identity) throw new Error("Fixture provisioning identity changed; use a new output directory");
  const manifest = { schema_version: 1, identity, state: "creating", router: cfg.router };
  await atomicJson(manifestFile,manifest);
  const recorder = new FixtureRecorder(path.join(output,"fixtures.sqlite"),{ kind: "fixtures", identity });
  setFixtureRecorder(recorder);
  let setup={stage:"merchants",superposition:{status:cfg.superposition?"pending":"skipped"}};
  const report=async changes=>{setup={...setup,...changes};await onProgress(setup);};
  try {
    await report({stage:"merchants"});
    const result = await provision(cfg);
    await report({stage:"superposition"});
    const superposition = await configureSuperposition(cfg.superposition,recorder,result.merchants,result.organization_id,superposition=>report({superposition}));
    const merchantData = await readFile(cfg.output,"utf8");
    recorder.metadata.superposition = superposition;
    recorder.close();
    await atomicJson(manifestFile,{ ...manifest, state: "ready", ready_at: new Date().toISOString(),
      organization_id: result.organization_id, merchant_count: result.merchants.length,
      merchants_sha256: digest(merchantData), superposition });
    await report({stage:"ready"});
    return { manifest: manifestFile, merchant_count: result.merchants.length };
  } catch (error) {
    await report({stage:"failed",failedStage:setup.stage}).catch(()=>{});
    try { recorder.close(error); } catch (_) { /* initial error is authoritative */ }
    await atomicJson(manifestFile,{ ...manifest,state: "failed",error: error.message });
    throw error;
  } finally { setFixtureRecorder(null); }
}

// fixtureInputs are the fixture set's decrypted values (network tokens). They go
// only into the config k6 reads, never into run metadata.
export async function load(configPath,fixturePath,output,binary = path.join(root,"bin/k6-sqlite"),{ recording = true, telemetry = false, timing = false, fixtureInputs = null } = {}) {
  const config = JSON.parse(await readFile(configPath,"utf8"));
  if(config.environment)requireSupportedEnvironment(config.environment);
  if(config.connectors)config.connectors=normalizeConnectorPlan(config.connectors);
  config.scenarios=normalizePaymentFlows(config.scenarios);assertSupportedPaymentFlows(config.scenarios);
  fixturePath = path.resolve(fixturePath); output = path.resolve(output); binary = path.resolve(binary);
  const manifest = JSON.parse(await readFile(path.join(fixturePath,"manifest.json"),"utf8"));
  if (manifest.schema_version !== 1 || manifest.state !== "ready") throw new Error("Load requires a ready fixture manifest");
  const merchantsFile = path.join(fixturePath,"merchants.json");
  const merchants = await readFile(merchantsFile,"utf8");
  if (digest(merchants) !== manifest.merchants_sha256) throw new Error("Fixture credentials changed since readiness verification; rerun fixtures");
  if(config.connectors)for(const merchant of JSON.parse(merchants))for(const row of config.connectors.mix)if(!merchant.connector_accounts?.[row.connector]&&!(row.connector==='stripe_test'&&config.connectors.mix.length===1&&merchant.merchant_connector_id))throw new Error(`Fixture is missing ${row.connector}; create compatible fixtures first`);
  if (config.services?.router?.replace(/\/$/,"") !== manifest.router) throw new Error("Load router must match fixture router");
  await access(binary);
  await mkdir(output,{ recursive: true,mode: 0o700 });
  const database = path.join(output,"results.sqlite");
  try { await access(database); throw new Error("Run database already exists; use a new output directory"); } catch (error) { if (error.code !== "ENOENT") throw error; }
  config.merchant_pool = { file: merchantsFile }; delete config.merchant;
  const generatedConfig = path.join(output,"load-config.json");
  await atomicJson(generatedConfig,fixtureInputs?{...config,fixture_inputs:fixtureInputs}:config);
  // The generated script runs from the output directory, so its imports become absolute.
  const source = (await readFile(path.join(root,"scenario-mix.js"),"utf8"))
    .replace('"./recording-client.js"',JSON.stringify(path.join(root,'recording-client.js')))
    .replace("'./connectors.mjs'",JSON.stringify(path.join(root,'connectors.mjs')))
    .replace("'../../console/src/flow-requests.mjs'",JSON.stringify(path.join(root,'../../console/src/flow-requests.mjs')))
    .replace('"./server-latency.mjs"',JSON.stringify(path.join(root,'server-latency.mjs')));
  const script = path.join(output,"scenario-mix.generated.js");
  await writeFile(script,source,{ mode: 0o600 });
  const runId = randomUUID();
  // Run metadata never carries fixture values, even when this config holds them (distributed workers).
  const { fixture_inputs: _fixtureInputs, ...recorded } = config;
  const metadata = { fixtures_sha256: digest(JSON.stringify(manifest)), load_config_sha256: digest(JSON.stringify(recorded)),
    environment:config.environment??null,mode: config.mode ?? null, profile:config.profile ?? null,fixture_set:config.fixtureSet ?? null,
    offered_tps:config.load.total_rps ?? Math.max(config.load.start_rps || 0,...(config.load.stages || []).map(s=>s.target_rps)),
    superposition: manifest.superposition, load: config.load, scenarios: recorded.scenarios };
  // Smoke tests reuse the recorder output's bounded metrics collector without
  // calling its response-recording API. Its temporary database is removed
  // below, leaving only the lightweight progress samples used by the UI.
  const args = ["run",...((recording || telemetry) ? ["--out","sqlite-recorder"] : []),script];
  const timingArgs = process.platform === 'darwin' ? ['-l','-p',binary,...args]
    : ['-f','real %e\nuser %U\nsys %S\nmax_rss_kb %M',binary,...args];
  const child = spawn(timing ? "/usr/bin/time" : binary,timing ? timingArgs : args,{
    detached: process.platform !== "win32",
    stdio: timing ? ["inherit","inherit","pipe"] : "inherit", env: { ...process.env, RECORDING_DISABLED: recording ? "" : "1", SQLITE_RECORDER_REQUIRED: recording ? "1" : "",
      SCENARIO_MIX_CONFIG: generatedConfig, OUTPUT_DIR: output,SUMMARY_OUTPUT: "summary.json",
      SQLITE_RECORDER_DB: database,SQLITE_RECORDER_RUN_ID: runId,SQLITE_RECORDER_METADATA: JSON.stringify(metadata) },
  });
  let stderr = "";
  if (timing) child.stderr.on("data",(chunk) => { stderr += chunk; process.stderr.write(chunk); });
  const signals = ["SIGINT","SIGTERM"];
  const forward = (signal) => {
    if (child.pid == null) return;
    try { if (process.platform === "win32") child.kill(signal); else process.kill(-child.pid,signal); }
    catch (error) { if (error.code !== "ESRCH") throw error; }
  };
  const handlers = signals.map((signal) => { const handler = () => forward(signal); process.on(signal,handler); return handler; });
  let code;
  try {
    // A failed spawn or a fast exit can happen before the PID file is written.
    const exited = new Promise((resolve,reject) => {
      child.once("error",reject);
      child.once("close",(exitCode) => {
        // A recorder that crashed cannot stop k6, which shares its process group.
        try { forward("SIGKILL"); } catch { /* the group has already exited */ }
        resolve(exitCode ?? 1);
      });
    });
    const pidFile = process.env.K6_PID_FILE;
    const written = pidFile && child.pid != null ? atomicJson(pidFile,{ pid:child.pid }) : null;
    [code] = await Promise.all([exited,written]);
  } catch (error) {
    // Do not leave an untracked load running if the console cannot save its PID.
    if (child.exitCode == null && child.signalCode == null) forward("SIGKILL");
    throw error;
  } finally { signals.forEach((signal,i) => process.removeListener(signal,handlers[i])); }
  const cpu = timing ? Object.fromEntries([...stderr.matchAll(/^(real|user|sys)\s+(\d+(?:\.\d+)?)$/gm)].map((m) => [m[1],Number(m[2])])) : null;
  if (cpu) {
    const rss = /(?:^max_rss_kb (\d+)|^\s*(\d+)\s+maximum resident set size)/m.exec(stderr);
    cpu.max_rss_kb = rss ? Number(rss[1] || rss[2]) / (rss[1] ? 1 : 1024) : null;
  }
  if(process.env.SQLITE_RECORDER_CONTROL_FILE) {
    const control=JSON.parse(await readFile(process.env.SQLITE_RECORDER_CONTROL_FILE,'utf8'));
    if(control.state==='completed') {
      const summary=JSON.parse(await readFile(path.join(output,'summary.json'),'utf8'));
      const failedThreshold=Object.values(summary.metrics || {}).some(metric=>Object.values(metric.thresholds || {}).some(threshold=>threshold.ok===false));
      code=failedThreshold?99:0;
    }
  }
  if (!recording) {
    if(telemetry)await Promise.all([database,`${database}-wal`,`${database}-shm`].map(file=>unlink(file).catch(error=>{if(error.code!=='ENOENT')throw error;})));
    return { run_id: runId, exitCode: code,cpu };
  }
  const quote = (value) => `'${String(value).replaceAll("'", "'\\''")}'`;
  if (!process.env.LOADTEST_CONSOLE_JOB) console.log(`\nReconcile this run (replace payments.csv with your CSV):\nnode ${quote(path.join(root,"run.mjs"))} reconcile --db ${quote(database)} --csv payments.csv --output ${quote(path.join(output,"reconciliation.csv"))}\n`);
  try { await access(database); } catch(error) { if(error.code==='ENOENT')throw new Error(`k6 exited ${code} before recording initialized; see Diagnostics`);throw error; }
  const db = new DatabaseSync(database,{ readOnly: true });
  try {
    const run = db.prepare("SELECT * FROM runs WHERE run_id=?").get(runId);
    if (!run || run.recording_state !== "complete" || run.enqueued !== run.persisted) throw new Error(`Run ${runId} has incomplete recording`);
  } finally { db.close(); }
  return { run_id: runId, database,exitCode: code,cpu };
}

function argumentsFor(command,args) {
  const allowed = { fixtures:["config","output"],load:["config","fixtures","output","k6"],
    reconcile:["db","csv","output","run-id","allow-incomplete"] }[command];
  if (!allowed) throw new Error("Usage: node run.mjs fixtures|load|reconcile --help");
  const values = {};
  for (let i=0;i<args.length;i++) {
    if (args[i] === "--help") return null;
    const key = args[i].replace(/^--/,"");
    if (!args[i].startsWith("--") || !allowed.includes(key) || key in values) throw new Error(`Invalid or duplicate argument: ${args[i]}`);
    if (key === "allow-incomplete") { values[key] = true; continue; }
    if (!args[i+1] || args[i+1].startsWith("--")) throw new Error(`Missing value for --${key}`);
    values[key] = args[++i];
  }
  const required = command === "fixtures" ? ["config","output"] : command === "load" ? ["config","fixtures","output"] : ["db","csv","output"];
  for (const key of required) if (!values[key]) throw new Error(`--${key} is required`);
  return values;
}
export async function main(args = process.argv.slice(2)) {
  const command = args[0]; const flags = argumentsFor(command,args.slice(1));
  if (!flags) {
    console.log("fixtures --config provision.json --output fixtures/\nload --config load.json --fixtures fixtures/ --output run/ [--k6 binary]\nreconcile --db run/results.sqlite --csv payments.csv --output reconciliation.csv [--run-id id] [--allow-incomplete]");
    return;
  }
  const result = command === "fixtures" ? await fixtures(flags.config,flags.output)
    : command === "load" ? await load(flags.config,flags.fixtures,flags.output,flags.k6)
    : await reconcile({ db:flags.db,csv:flags.csv,output:flags.output,runId:flags["run-id"],allowIncomplete:flags["allow-incomplete"] });
  console.log(JSON.stringify(result,null,2)); process.exitCode = result.exitCode || 0;
}
if (process.argv[1] && import.meta.url === pathToFileURL(path.resolve(process.argv[1])).href) {
  main().catch((error) => { console.error(error.stack || error.message); process.exitCode = 1; });
}
