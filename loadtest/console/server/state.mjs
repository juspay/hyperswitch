import {grafanaConnection,migrateGrafanaPanels,prepareGrafanaSettings} from './grafana-settings.mjs';
import {isDeepStrictEqual} from 'node:util';
import { DatabaseSync } from 'node:sqlite';
import { mkdirSync, readFileSync, writeFileSync, chmodSync } from 'node:fs';
import { readFile, writeFile, rename } from 'node:fs/promises';
import path from 'node:path';
import {loadShape} from '../src/load-shape.mjs';
import {defaultCriteria} from './acceptance.mjs';
import {validateResultsLimits} from '../src/results-limits.mjs';
import {decodeStages,encodeStages} from '../src/ramp-editor.mjs';
import {validateEnvironment} from '../src/environments.mjs';
import {normalizePaymentFlows} from '../src/payment-flows.mjs';
import {hasCertificate} from './certificates.mjs';
import {requireBoundSecret,databaseTestConnection,sameEndpoint} from './connection-secrets.mjs';

export const consoleRoot = path.resolve(process.env.LOADTEST_CONSOLE_ROOT || process.cwd());
export const loadtestRoot = path.resolve(process.env.LOADTEST_ROOT || path.join(consoleRoot, '..'));
export const dataRoot = path.resolve(process.env.LOADTEST_DATA_DIR || path.join(consoleRoot, '.data'));
export const configPath = path.join(dataRoot, 'config.json');
export const localPath = path.join(dataRoot, 'settings.json');
export const workerPath = path.join(consoleRoot, 'server', 'query-worker.mjs');
let database;

export function controlDb() {
  if (database) return database;
  mkdirSync(dataRoot, { recursive: true, mode: 0o700 });
  database = new DatabaseSync(path.join(dataRoot, 'console.sqlite'));
  chmodSync(path.join(dataRoot, 'console.sqlite'), 0o600);
  database.exec(`PRAGMA journal_mode=WAL; PRAGMA busy_timeout=5000;
    CREATE TABLE IF NOT EXISTS console_preferences(key TEXT PRIMARY KEY,value TEXT NOT NULL);
    CREATE TABLE IF NOT EXISTS archived_profiles(profile_id TEXT PRIMARY KEY,archived_at INTEGER NOT NULL);
    CREATE TABLE IF NOT EXISTS profiles(id TEXT PRIMARY KEY,name TEXT NOT NULL,version INTEGER NOT NULL,updated_at INTEGER NOT NULL);
    CREATE TABLE IF NOT EXISTS profile_versions(profile_id TEXT NOT NULL,version INTEGER NOT NULL,body TEXT NOT NULL,PRIMARY KEY(profile_id,version));
    CREATE TABLE IF NOT EXISTS fixture_sets(id TEXT PRIMARY KEY,mode TEXT NOT NULL,merchant_count INTEGER NOT NULL,signature TEXT NOT NULL,path TEXT NOT NULL,status TEXT NOT NULL,job_id TEXT,created_at INTEGER NOT NULL);
    CREATE TABLE IF NOT EXISTS sessions(token TEXT PRIMARY KEY,expires INTEGER NOT NULL);
    CREATE TABLE IF NOT EXISTS login_limits(key TEXT PRIMARY KEY,failures INTEGER NOT NULL,reset_at INTEGER NOT NULL);
    CREATE TABLE IF NOT EXISTS jobs(id TEXT PRIMARY KEY,kind TEXT NOT NULL,mode TEXT,status TEXT NOT NULL,
      started_at INTEGER NOT NULL,ended_at INTEGER,exit_code INTEGER,run_path TEXT,config_path TEXT,
      output TEXT NOT NULL DEFAULT '',progress TEXT NOT NULL DEFAULT '{}',result TEXT,error TEXT);
    CREATE TABLE IF NOT EXISTS job_events(event_id INTEGER PRIMARY KEY AUTOINCREMENT,job_id TEXT NOT NULL,at INTEGER NOT NULL,kind TEXT NOT NULL,message TEXT NOT NULL);
    CREATE INDEX IF NOT EXISTS events_job ON job_events(job_id,event_id);
    CREATE TABLE IF NOT EXISTS load_workers(id TEXT PRIMARY KEY,name TEXT NOT NULL,token_hash TEXT NOT NULL UNIQUE,status TEXT NOT NULL,
      labels TEXT NOT NULL DEFAULT '{}',capacity_tps INTEGER NOT NULL,capacity_vus INTEGER NOT NULL,version TEXT,created_at INTEGER NOT NULL,last_seen INTEGER NOT NULL);
    CREATE TABLE IF NOT EXISTS worker_commands(id TEXT PRIMARY KEY,worker_id TEXT NOT NULL,run_id TEXT,revision INTEGER NOT NULL,kind TEXT NOT NULL,
      payload TEXT NOT NULL,status TEXT NOT NULL,created_at INTEGER NOT NULL,acked_at INTEGER,result TEXT,
      UNIQUE(worker_id,revision),FOREIGN KEY(worker_id) REFERENCES load_workers(id));
    CREATE INDEX IF NOT EXISTS worker_commands_pending ON worker_commands(worker_id,status,revision);
    CREATE TABLE IF NOT EXISTS run_shards(id TEXT PRIMARY KEY,run_id TEXT NOT NULL,worker_id TEXT NOT NULL,status TEXT NOT NULL,
      offered_tps REAL NOT NULL,segment_start REAL NOT NULL,segment_end REAL NOT NULL,artifact_path TEXT,error TEXT,updated_at INTEGER NOT NULL,
      progress TEXT NOT NULL DEFAULT '{}',
      FOREIGN KEY(worker_id) REFERENCES load_workers(id));
    CREATE INDEX IF NOT EXISTS run_shards_run ON run_shards(run_id);
    DROP INDEX IF EXISTS single_generator;
    CREATE UNIQUE INDEX single_generator ON jobs((1))
      WHERE kind IN ('fixtures','load','smoke') AND status IN ('starting','running','pausing','paused','cancelling');`);
  if(!database.prepare("SELECT 1 FROM pragma_table_info('run_shards') WHERE name='progress'").get())database.exec("ALTER TABLE run_shards ADD COLUMN progress TEXT NOT NULL DEFAULT '{}'");
  if(!database.prepare("SELECT 1 FROM pragma_table_info('profiles') WHERE name='created_at'").get()){
    // Older records only have a last-saved timestamp; preserve that as the
    // creation-time fallback once, then keep it unchanged on subsequent edits.
    database.exec('ALTER TABLE profiles ADD COLUMN created_at INTEGER NOT NULL DEFAULT 0; UPDATE profiles SET created_at=updated_at WHERE created_at=0');
  }
  return database;
}

export function readJsonSync(file, fallback = null) {
  try { return JSON.parse(readFileSync(file, 'utf8')); }
  catch (e) { if (e.code === 'ENOENT') return fallback; throw e; }
}
export async function readJson(file, fallback = null) {
  try { return JSON.parse(await readFile(file, 'utf8')); }
  catch (e) { if (e.code === 'ENOENT') return fallback; throw e; }
}
export async function atomicJson(file, value) {
  const temporary = `${file}.${process.pid}.tmp`;
  await writeFile(temporary, JSON.stringify(value, null, 2) + '\n', { mode: 0o600 });
  await rename(temporary, file);
}

export function initializeConfig() {
  mkdirSync(dataRoot, { recursive: true, mode: 0o700 });
  if (!readJsonSync(configPath)) {
    const source = path.resolve(process.env.LOADTEST_CONFIG_FILE || path.join(loadtestRoot, 'loadtest.config.json'));
    const legacy = readJsonSync(source);
    const config = legacy || readJsonSync(path.join(loadtestRoot, 'loadtest.config.example.json'));
    if (!config) throw new Error('Load-test configuration is missing');
    config.output = legacy ? path.resolve(path.dirname(source), config.output || 'artifacts') : path.join(dataRoot, 'artifacts');
    writeFileSync(configPath, JSON.stringify(config, null, 2), { mode: 0o600 });
  }
}

export function localSettings() {
  const saved=readJsonSync(localPath, readJsonSync(path.join(consoleRoot, '.console-state.json'), {}));
  const pgSslMode=process.env.PGSSLMODE || '';
  const forcedTlsMode=process.env.LOADTEST_DB_TLS==='1'||['verify-ca','verify-full'].includes(pgSslMode)?'verify':pgSslMode==='require'?'require':'';
  const base={mode:'single',grafana:{baseUrl:process.env.GRAFANA_URL || 'http://localhost:3002',panels:migrateGrafanaPanels(),presetsVersion:2},
    smokeTest:{enabled:true,rps:1,durationSeconds:10},database:{host:process.env.PGHOST || '127.0.0.1',port:Number(process.env.PGPORT || 5432),
      database:process.env.PGDATABASE || 'hyperswitch_db',user:process.env.PGUSER || '',password:process.env.PGPASSWORD || '',tlsMode:forcedTlsMode || 'disable',caPath:process.env.PGSSLROOTCERT || '',caCertificateId:'',serverName:process.env.PGSSLSERVERNAME||''}};
  return {
    ...base,...saved,grafana:{...base.grafana,...saved.grafana,
      panels:migrateGrafanaPanels(saved.grafana),presetsVersion:2},
    database:{...base.database,...saved.database,tlsMode:forcedTlsMode || saved.database?.tlsMode || (saved.database?.ssl?'verify':'disable'),...(forcedTlsMode&&process.env.PGSSLROOTCERT?{caPath:process.env.PGSSLROOTCERT}:{})},smokeTest:{...base.smokeTest,...saved.smokeTest}
  };
}

export function activeEnvironment(){
 initializeConfig();const c=readJsonSync(configPath),l=localSettings();
 if(c.environment||l.environment)return c.environment||l.environment;
 const targets=controlDb().prepare("SELECT value FROM console_preferences WHERE key='fault-targets'").get();
 let loopback=false;try{loopback=['localhost','127.0.0.1','[::1]'].includes(new URL(c.services.router).hostname);}catch{}
 if(targets){const list=JSON.parse(targets.value);if(list.length&&list.every(t=>t.environment==='cloud'||t.adapter?.startsWith('gcp-')))return loopback?'unassigned':'gcp';}
 if(loopback)return 'local';
 return 'unassigned';
}
const connectionBundle=(config,local)=>({services:config.services,fixtures:config.fixtures,target_headers:config.target_headers,database:local.database,grafana:local.grafana});
function settingsSource(environment){
 const c=structuredClone(readJsonSync(configPath)),l=structuredClone(localSettings()),active=activeEnvironment();
 if(environment&&environment!==active){
  validateEnvironment(environment);
  const saved=l.environmentProfiles?.[environment];
  const source=saved||{services:{router:environment==='local'?'http://127.0.0.1:8080':'https://router.invalid',modular_pm:environment==='local'?'http://127.0.0.1:8081/v2':'https://payment-methods.invalid/v2'},fixtures:{...c.fixtures,admin_api_key:'',connector:{connector_name:'stripe_test',connector_account_details:{auth_type:'HeaderKey',api_key:'local-test'},test_mode:true},superposition:{endpoint:environment==='local'?'http://127.0.0.1:8082':'https://superposition.invalid',token:'',organization_id:environment==='local'?'localorg':'',workspace_id:environment==='local'?'dev':'',defaults:c.fixtures.superposition?.defaults}},target_headers:{},database:{host:environment==='local'?'127.0.0.1':'',port:5432,database:'hyperswitch_db',user:'',password:'',tlsMode:environment==='local'?'disable':'verify',caPath:'',caCertificateId:''},grafana:{baseUrl:'http://localhost:3002',panels:[]}};
  Object.assign(c,{services:source.services,fixtures:source.fixtures,target_headers:source.target_headers});Object.assign(l,{database:source.database,grafana:{...source.grafana,panels:migrateGrafanaPanels(source.grafana),presetsVersion:2}});
 }
 return {config:c,local:l,environment:environment||active};
}
export function environmentGrafana(environment){return settingsSource(environment).local.grafana;}
export function environmentDatabase(environment){return settingsSource(environment).local.database;}
export function publicSettings(environment=null) {
  initializeConfig();
  const source=settingsSource(environment),c=source.config,l=source.local,sp=c.fixtures?.superposition||{};
  let grafanaIdentity;try{grafanaIdentity=grafanaConnection({},l.grafana);}catch{ /* Credentials may be unconfigured in this environment. */ }
  return {
    customFaultCommands:process.env.LOADTEST_ALLOW_CUSTOM_COMMANDS==='true',
    environment:source.environment,mode: l.mode, router: c.services.router, modularPm: c.services.modular_pm,
    adminApiKey: '', hasAdminApiKey: Boolean(c.fixtures.admin_api_key), connector: c.fixtures.connector?.connector_name || 'stripe_test',
    totalRps: loadShape(c.load).peak, durationSeconds: loadShape(c.load).duration,
    loadShape:c.load.stages?'staged':'flat',startRps:c.load.start_rps ?? c.load.stages?.[0]?.target_rps ?? 10,stagesJson:JSON.stringify(c.load.stages || [{target_rps:100,duration_seconds:60},{target_rps:500,duration_seconds:60},{target_rps:1000,duration_seconds:1800}],null,2),
    acceptance:{...defaultCriteria,...c.acceptance},
    resultsLimits:validateResultsLimits(c.resultsLimits),
    preAllocatedVusMultiplier: c.load.pre_allocated_vus_multiplier ?? 3, maxVusMultiplier: c.load.max_vus_multiplier ?? 10,
    scenarios: normalizePaymentFlows(c.scenarios),
    superposition: { endpoint: sp.endpoint, token: '', hasToken: Boolean(sp.token), accessHeader:sp.access_header || 'authorization', organizationId: sp.organization_id,
      workspaceId: sp.workspace_id, refreshSeconds: sp.refresh_interval_seconds ?? 30,pollSeconds:sp.poll_interval_seconds ?? 5, defaultsJson: JSON.stringify(sp.defaults || {}, null, 2) },
    grafana: { baseUrl:l.grafana.baseUrl,panels:l.grafana.panels,revision:l.grafana.revision||'',token:'',hasToken:Boolean(grafanaIdentity?.token),hasIdentity:Boolean(grafanaIdentity) },
    smokeTest:l.smokeTest,workerEnrollmentConfigured:Boolean(process.env.LOADTEST_WORKER_ENROLLMENT_TOKEN),
    database: { host: l.database.host, port: l.database.port, database: l.database.database, user: l.database.user,
      tlsMode:l.database.tlsMode || (l.database.ssl?'verify':'disable'),caPath:l.database.caPath || '',caCertificateId:l.database.caCertificateId || '',serverName:l.database.serverName||'', password: '', hasPassword: Boolean(l.database.password) }
  };
}

export const flows = ['guest','cit_on_session','cit_off_session','ptv_on_session','ptv_off_session','cit_metadata_changed','sdk_checkout','mit','saved_card_checkout','nt_mit_ntid','nt_cit_cryptogram'];
export function configuredVus(load={}) {
  const pre=Number(load.pre_allocated_vus_multiplier ?? 3),max=Number(load.max_vus_multiplier ?? 10);
  if(!(Number.isFinite(pre)&&Number.isFinite(max)&&pre>0&&max>=pre))throw new Error('VU multipliers must satisfy 0 < preallocated <= max');
  return {pre_allocated_vus_multiplier:pre,max_vus_multiplier:max};
}
export function withConfiguredVus(load,settings) { return {...load,...configuredVus(settings),...(settings?.request_timeout_ms!=null?{request_timeout_ms:settings.request_timeout_ms}:{})}; }
export function httpUrl(value) {
  const u = new URL(value);
  if (!['http:', 'https:'].includes(u.protocol) || u.username || u.password) throw new Error('Use an HTTP(S) URL without embedded credentials');
  return u;
}
export function panelPath(value, base) {
  const u = httpUrl(new URL(value, httpUrl(base)).href);
  if (u.origin !== new URL(base).origin) throw new Error('Set Settings → Grafana → Base URL to this Grafana server before adding its panels');
  const route = u.pathname.match(/^\/(?:grafana\/)?(d|d-solo)\/(.+)$/);
  if (!route) throw new Error('Paste a Grafana panel embed URL or a dashboard URL with a selected panel');
  const selected = u.searchParams.get('panelId') || u.searchParams.get('viewPanel');
  const panel = selected?.match(/^panel-(\d+)$/)?.[1] || selected;
  if (!panel) throw new Error('Select a panel in Grafana, then use Share → Embed. A dashboard URL alone does not identify the panel');
  u.pathname = '/grafana/d-solo/' + route[2];
  u.searchParams.set('panelId', panel);
  if(!u.searchParams.has('theme'))u.searchParams.set('theme','light');
  u.searchParams.delete('viewPanel');
  return u.pathname + u.search;
}

export function validateSettings(input) {
  const source=settingsSource(input.environment),current=source.config,local=source.local;
  if(input.loadShape!=null&&!['flat','staged'].includes(input.loadShape))throw new Error('Invalid load shape');
  if (!['single','tenancy'].includes(input.mode)) throw new Error('Invalid merchant mode');
  for (const value of [input.router,input.modularPm,input.superposition.endpoint,input.grafana.baseUrl]) httpUrl(value);
  if (!Array.isArray(input.scenarios) || !input.scenarios.length || input.scenarios.length > 50) throw new Error('Choose 1–50 flows');
  const names = new Set();
  for (const f of input.scenarios) {
    if (!/^[A-Za-z0-9_]{1,80}$/.test(f.name) || names.has(f.name) || !flows.includes(f.scenario)
      || !Number.isFinite(Number(f.weight)) || Number(f.weight) < 0 || Number(f.weight) > 100) throw new Error('Invalid or duplicate flow');
    names.add(f.name);
  }
  if (input.scenarios.reduce((s,f)=>s+Number(f.weight),0) !== 100) throw new Error('Flow weights must total 100%');
  for (const v of [input.totalRps,input.durationSeconds]) if (!Number.isSafeInteger(Number(v)) || v < 1) throw new Error('Rate and duration must be positive integers');
  const defaults = JSON.parse(input.superposition.defaultsJson);
  if (!defaults || typeof defaults !== 'object' || Array.isArray(defaults)) throw new Error('Defaults must be an object');
  const refresh = Number(input.superposition.refreshSeconds);
  if (!Number.isFinite(refresh) || refresh < 0) throw new Error('Invalid refresh wait');
  const poll = Number(input.superposition.pollSeconds ?? 5);
  if (!Number.isFinite(poll) || poll < 0.25 || poll > 60) throw new Error('Superposition poll interval must be 0.25–60 seconds');
  const accessHeader=String(input.superposition.accessHeader || 'authorization');
  if(!['authorization','x-superposition-access'].includes(accessHeader))throw new Error('Invalid Superposition authentication method');
  const {pre_allocated_vus_multiplier:pre,max_vus_multiplier:max}=configuredVus({
    pre_allocated_vus_multiplier:input.preAllocatedVusMultiplier ?? current.load.pre_allocated_vus_multiplier,
    max_vus_multiplier:input.maxVusMultiplier ?? current.load.max_vus_multiplier
  });
  const dbPort = Number(input.database.port);
  if (!Number.isInteger(dbPort) || dbPort < 1 || dbPort > 65535) throw new Error('Invalid database port');
  const tlsMode=String(input.database.tlsMode || (input.database.ssl?'verify':'disable'));
  if(!['disable','require','verify'].includes(tlsMode))throw new Error('Invalid database TLS mode');
  const serverName=String(input.database.serverName||'').trim();
  if(serverName&&!/^(?=.{1,253}$)[a-zA-Z0-9](?:[a-zA-Z0-9.-]*[a-zA-Z0-9])?$/.test(serverName))throw new Error('Use a DNS hostname for the database TLS server name');
  const caPath=String(input.database.caPath || '').trim();
  if(caPath&&!path.isAbsolute(caPath))throw new Error('Database CA certificate path must be absolute');
  const caCertificateId=String(input.database.caCertificateId || '').trim();
  if(caCertificateId&&!hasCertificate(dataRoot,caCertificateId))throw new Error('Imported database CA certificate does not exist');
  const grafana=prepareGrafanaSettings(input.grafana,local.grafana);
  const next = structuredClone(current);
  next.services = { ...next.services,router: input.router,modular_pm:input.modularPm };
  next.load = { ...next.load,total_rps:Number(input.totalRps),duration_seconds:Number(input.durationSeconds),pre_allocated_vus_multiplier:pre,max_vus_multiplier:max };
  delete next.load.phases;
  delete next.load.stages;delete next.load.start_rps;
  if(input.loadShape==='staged'){
    const stages=JSON.parse(input.stagesJson);
    if(!Array.isArray(stages)||stages.length<1||stages.length>50||stages.some(s=>!Number.isFinite(s.target_rps)||s.target_rps<=0||!Number.isInteger(s.duration_seconds)||s.duration_seconds<1))throw new Error('Choose 1–50 positive TPS stages with integer durations');
    const start=Number(input.startRps);if(!Number.isFinite(start)||start<0)throw new Error('Starting TPS must be nonnegative');
    next.load.stages=encodeStages(decodeStages(JSON.stringify(stages),start),start);next.load.start_rps=start;delete next.load.total_rps;delete next.load.duration_seconds;
  }
  const criteria={...defaultCriteria,...input.acceptance};
  for(const v of Object.values(criteria))if(!Number.isFinite(Number(v))||Number(v)<0)throw new Error('Invalid acceptance criteria');
  if(criteria.minimumSuccessRatio>1||criteria.maximumErrorPercent>100)throw new Error('Invalid acceptance percentage');
  next.acceptance=Object.fromEntries(Object.keys(defaultCriteria).map(k=>[k,Number(criteria[k])]));
  next.resultsLimits=validateResultsLimits(input.resultsLimits??current.resultsLimits);
  // Request edits belong to fixture sets (fixture-inputs.mjs), not scenarios.
  next.scenarios = normalizePaymentFlows(input.scenarios).map(f=>({name:f.name,scenario:f.scenario,merchant_path:f.merchant_path,weight:Number(f.weight)}));
  next.fixtures.router = input.router;
  if (input.adminApiKey) next.fixtures.admin_api_key = input.adminApiKey;
  next.fixtures.connector.connector_name = input.connector;
  next.fixtures.superposition = { ...next.fixtures.superposition,endpoint:input.superposition.endpoint,
    access_header:accessHeader,organization_id:input.superposition.organizationId,workspace_id:input.superposition.workspaceId,defaults,refresh_interval_seconds:refresh,poll_interval_seconds:poll };
  if (input.superposition.token) next.fixtures.superposition.token = input.superposition.token;
  const smoke=input.smokeTest || local.smokeTest;
  if(typeof smoke.enabled!=='boolean'||!Number.isInteger(Number(smoke.rps))||smoke.rps<1||smoke.rps>100||!Number.isInteger(Number(smoke.durationSeconds))||smoke.durationSeconds<1||smoke.durationSeconds>300)throw new Error('Invalid smoke-test defaults');
  next.environment=validateEnvironment(input.environment||activeEnvironment());
  return {config:next,local:{ ...local,environment:next.environment,mode:input.mode,grafana,smokeTest:{enabled:smoke.enabled,rps:Number(smoke.rps),durationSeconds:Number(smoke.durationSeconds)}, database:{
    host:input.database.host,port:dbPort,database:input.database.database,user:input.database.user,tlsMode,caPath,caCertificateId,serverName,
    password:input.database.password || local.database.password } }};
}

export async function saveSettings(input,{databaseTest=async database=>(await import('./workers.mjs')).queryWorker('database-test',{database})}={}) {
  initializeConfig();
  const beforeConfig=readJsonSync(configPath),beforeLocal=localSettings(),before=activeEnvironment();
  const {config,local}=validateSettings(input);
  const assertCredentials=()=>{
   const source=settingsSource(input.environment);
   requireBoundSecret(source.config.fixtures.admin_api_key,input.adminApiKey,sameEndpoint(source.config.services.router,input.router),'Router admin key');
   requireBoundSecret(source.config.fixtures.superposition?.token,input.superposition.token,sameEndpoint(source.config.fixtures.superposition.endpoint,input.superposition.endpoint),'Superposition token');
   databaseTestConnection(source.local.database,input.database);
  };
  if(config.environment!==before||!isDeepStrictEqual({...connectionBundle(config,local),grafana:null},{...connectionBundle(beforeConfig,beforeLocal),grafana:null})){
   const busy=()=>Boolean(controlDb().prepare("SELECT 1 FROM jobs WHERE status IN ('starting','running','pausing','paused','cancelling') LIMIT 1").get());
   const ledgerPath=path.join(dataRoot,'fault-ledger.json'),recovery=readJsonSync(ledgerPath);
   if(busy()||recovery){
    // A failed TLS probe must not prevent repairing its own settings after load has stopped.
    // Keep provider, endpoint, credentials and every other connection frozen.
    const withoutTls=({tlsMode,caPath,caCertificateId,...database})=>database;
    const comparable=(c,l)=>({...connectionBundle(c,l),grafana:null,database:withoutTls(l.database)});
    const tlsRepair=!busy()&&before===config.environment&&recovery?.target?.adapter==='gcp-alloydb'&&recovery.action==='failover'&&['restoring','recovery_failed'].includes(recovery.status)&&isDeepStrictEqual(comparable(config,local),comparable(beforeConfig,beforeLocal));
    if(!tlsRepair)throw new Error('Finish active jobs and fault recovery before changing environment or connections');
    assertCredentials();
    if((await databaseTest(local.database))?.ok!==true)throw new Error('Database TLS repair could not be verified; settings were not saved');
    if(busy()||!isDeepStrictEqual(recovery,readJsonSync(ledgerPath)))throw new Error('Recovery state changed while testing the database; retry saving settings');
   }
  }
  assertCredentials();
  local.environmentProfiles={...beforeLocal.environmentProfiles};
  if(before!=='unassigned')local.environmentProfiles[before]=connectionBundle(beforeConfig,beforeLocal);
  local.environmentProfiles[config.environment]=connectionBundle(config,local);
  await atomicJson(configPath,config);await atomicJson(localPath,local);
  return publicSettings();
}

export async function saveConnections(input,options) {
  // Connection edits never depend on an unsaved profile in another screen.
  const current=publicSettings(input.environment);
  for(const key of ["environment","router","modularPm","adminApiKey","connector","superposition","grafana","database","smokeTest","preAllocatedVusMultiplier","maxVusMultiplier","resultsLimits"])if(input[key]!==undefined)current[key]=input[key];
  return saveSettings(current,options);
}

export function superpositionConnection(draft={},environment=null) {
  initializeConfig();
  const saved=settingsSource(environment).config.fixtures?.superposition || {};
  const defaults=draft.defaultsJson?JSON.parse(draft.defaultsJson):saved.defaults;
  return {
    ...saved,endpoint:draft.endpoint || saved.endpoint,token:requireBoundSecret(saved.token,draft.token,sameEndpoint(saved.endpoint,draft.endpoint||saved.endpoint),'Superposition token'),
    access_header:draft.accessHeader || saved.access_header || 'authorization',
    organization_id:draft.organizationId || saved.organization_id,workspace_id:draft.workspaceId || saved.workspace_id,defaults
  };
}

export function runDirectory(id) {
  const match = /^(single|tenancy):([A-Za-z0-9][A-Za-z0-9._-]*)$/.exec(id);
  if (!match) throw new Error('Invalid run ID');
  const c = readJsonSync(configPath);
  return { mode:match[1], name:match[2], path:path.join(c.output,match[1],'runs',match[2]) };
}

export function redact(value) {
  let text = String(value);
  const c = readJsonSync(configPath,{fixtures:{}}), l = localSettings();
  const secrets = [...Object.values(l.environmentProfiles||{}).flatMap(profile=>[profile.fixtures?.admin_api_key,profile.fixtures?.superposition?.token,profile.database?.password,...Object.values(profile.fixtures?.connector?.connector_account_details||{})]),...Object.values(c.fixtures.connector?.connector_account_details||{}),c.fixtures.admin_api_key,c.fixtures.superposition?.token,l.database.password,l.grafana.token,...Object.values(l.environmentProfiles||{}).map(p=>p.grafana?.token),process.env.GRAFANA_TOKEN,process.env.ROUTER_ADMIN_API_KEY,process.env.SUPERPOSITION_TOKEN];
  for (let s of secrets) { if (typeof s === 'string' && s.startsWith('${')) s = process.env[s.slice(2,-1)]; if(s) text=text.replaceAll(s,'[redacted]'); }
  return text;
}
