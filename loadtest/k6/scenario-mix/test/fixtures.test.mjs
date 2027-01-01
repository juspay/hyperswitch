import test from 'node:test';
import assert from 'node:assert/strict';
import { chmod, mkdtemp, writeFile, readFile } from 'node:fs/promises';
import { DatabaseSync } from 'node:sqlite';
import path from 'node:path';
import os from 'node:os';
import { fixtures,load } from '../run.mjs';
import { FixtureRecorder } from '../sqlite.mjs';
import { configureSuperposition } from '../superposition.mjs';

import { mockServer } from "./mock-server.mjs";

const temporary = () => mkdtemp(path.join(os.tmpdir(),'loadtest-fixtures-'));
async function configuration(dir,url,extras={}) {
 const cfg={router:url,admin_api_key:'admin-test',merchant_count:2,concurrency:2,merchant_id_prefix:'test',retry:{attempts:1,backoff_ms:1},
  connector:{connector_name:'stripe',connector_account_details:{auth_type:'HeaderKey',api_key:'test-key'},business_country:'US',business_label:'default'},
  superposition:{endpoint:url,token:'sp-test',organization_id:'sp-org',workspace_id:'test',refresh_interval_seconds:0,defaults:{flag:true}},...extras};
 const file=path.join(dir,'provision.json');await writeFile(file,JSON.stringify(cfg));return file;
}
test('fixtures are recorded, ready, and resumable without minting extra API keys',async() => {
 const {server,state,url}=await mockServer(); const dir=await temporary();state.requireAdminAuthorization=true;
 try {
  const cfg=await configuration(dir,url),output=path.join(dir,'fixtures');
  const setup=[];await fixtures(cfg,output,{onProgress:value=>setup.push(structuredClone(value))});const keys=state.keys;
  assert.equal(setup[0].stage,"merchants");assert.equal(setup.at(-1).stage,"ready");assert.ok(setup.some(s=>s.superposition.status==="applying"));assert.ok(setup.some(s=>s.superposition.status==="verifying"));
  const patches=state.patches;
  await fixtures(cfg,output); assert.equal(state.keys,keys);assert.equal(state.patches,patches);
  const manifest=JSON.parse(await readFile(path.join(output,'manifest.json'),'utf8'));
  assert.equal(manifest.state,'ready');assert.equal(manifest.merchant_count,2);assert.equal(manifest.superposition.version,'v1');
  const db=new DatabaseSync(path.join(output,'fixtures.sqlite'),{readOnly:true});
  assert.equal(db.prepare('SELECT COUNT(*) n FROM request_events').get().n,state.requests);
  assert.equal(db.prepare("SELECT COUNT(*) n FROM runs WHERE recording_state='complete'").get().n,2);db.close();
 } finally {server.close();}
});
test('Superposition changes only default values and skips unchanged defaults',async() => {
 const {server,state,url}=await mockServer();const dir=await temporary(),recorder=new FixtureRecorder(path.join(dir,'fixtures.sqlite'));
 const cfg={endpoint:url,token:'token',organization_id:'sp-org',workspace_id:'test',refresh_interval_seconds:0,defaults:{flag:true}};
 try {
  state.default=false;
  await configureSuperposition(cfg,recorder,[{merchant_id:'m',profile_id:'p'}],'o');assert.equal(state.patches,1);
  await configureSuperposition(cfg,recorder,[{merchant_id:'m',profile_id:'p'}],'o');assert.equal(state.patches,1);
 } finally {recorder.close();server.close();}
});

test('Superposition supports its access header authentication mode',async()=>{
 const requests=[];const server=(await import('node:http')).createServer((req,res)=>{requests.push(req.headers);res.writeHead(200,{'content-type':'application/json','x-config-version':'v1'});res.end(req.url==='/config/resolve'?'{"flag":true}':'{"value":true}');});
 await new Promise(resolve=>server.listen(0,'127.0.0.1',resolve));const recorder=new FixtureRecorder(path.join(await temporary(),'fixtures.sqlite'));
 try{await configureSuperposition({endpoint:`http://127.0.0.1:${server.address().port}`,token:'access-token',access_header:'x-superposition-access',organization_id:'org',workspace_id:'dev',refresh_interval_seconds:0,defaults:{flag:true}},recorder,[{merchant_id:'m',profile_id:'p'}],'org');assert.ok(requests.every(headers=>headers['x-superposition-access']==='access-token'&&!headers.authorization));}
 finally{recorder.close();server.close();}
});
test('partial connector failure resumes using checkpointed API keys and invalidates readiness',async() => {
 const {server,state,url}=await mockServer();const dir=await temporary();
 try {
  const cfg=await configuration(dir,url),output=path.join(dir,'fixtures');state.failConnector=true;
  await assert.rejects(fixtures(cfg,output),/fixtures failed/);assert.equal(state.keys,2);
  assert.equal(JSON.parse(await readFile(path.join(output,'manifest.json'),'utf8')).state,'failed');
  state.failConnector=false;await fixtures(cfg,output);assert.equal(state.keys,2);
 } finally {server.close();}
});
test('Superposition rejects unknown flags before writes and detects context conflicts',async() => {
 const {server,state,url}=await mockServer();const dir=await temporary(),recorder=new FixtureRecorder(path.join(dir,'fixtures.sqlite'));
 const cfg={endpoint:url,token:'token',organization_id:'sp-org',workspace_id:'test',refresh_interval_seconds:0,defaults:{flag:true,unknown:true}};
 try {
  await assert.rejects(configureSuperposition(cfg,recorder,[{merchant_id:'m',profile_id:'p'}],'o'),/404/);assert.equal(state.patches,0);
  cfg.defaults={flag:true};state.conflict=true;
  await assert.rejects(configureSuperposition(cfg,recorder,[{merchant_id:'m',profile_id:'p'}],'o'),/override conflict/);
 } finally {recorder.close();server.close();}
});
test('recorded k6 load covers supported payment-service flows and drains every response', {skip: !process.env.K6_SQLITE_BINARY},async() => {
 const {server,state,url}=await mockServer();const dir=await temporary();
 try {
  const cfg=await configuration(dir,url),output=path.join(dir,'fixtures');await fixtures(cfg,output);
  const before=state.requests;
  const scenarios=[['guest',20],['cit_on_session',15],['cit_off_session',20],['ptv_on_session',15],['ptv_off_session',15],['sdk_checkout',15]]
   .map(([scenario,weight],i)=>({name:`s${i}`,scenario,merchant_path:'modular',weight}));
  const config={services:{router:url,modular_pm:`${url}/v2`},load:{total_rps:20,duration_seconds:2},payment:{amount:100,currency:'USD',card:{card_number:'4242424242424242',card_exp_month:'10',card_exp_year:'35',card_cvc:'123'},metadata_update:{card_exp_month:'11'}},scenarios};
  const configPath=path.join(dir,'load.json');await writeFile(configPath,JSON.stringify(config));
  const result=await load(configPath,output,path.join(dir,'run'),process.env.K6_SQLITE_BINARY);assert.equal(result.exitCode,0);
  const summary=JSON.parse(await readFile(path.join(dir,'run','summary.json'),'utf8'));
  assert.ok(summary.metrics.http_reqs.values.count>100);
  assert.equal(summary.metrics.payment_confirm_server_latency_ms.values['p(99)'],12);assert.ok(state.latencyOptIns>0);
  const db=new DatabaseSync(result.database,{readOnly:true});
  const events=db.prepare('SELECT COUNT(*) n FROM request_events').get().n;
  assert.equal(events,state.requests-before);assert.ok(events>100);
  assert.equal(db.prepare('SELECT MIN(api_status_code) n FROM request_events').get().n,200);
  assert.equal(db.prepare("SELECT MIN(server_latency_ms) n FROM request_events WHERE operation='payment_confirm'").get().n,12);
  assert.ok(db.prepare('SELECT AVG(latency_ms) n FROM request_events').get().n>0);
  const operations=db.prepare('SELECT DISTINCT operation FROM request_events').all().map(r=>r.operation);
  for(const operation of ['customer_create','pm_session_create','pm_session_confirm','payment_create','payment_confirm','payment_method_list','session','eligibility']) assert.ok(operations.includes(operation),operation);
  assert.ok(db.prepare("SELECT COUNT(*) n FROM payments WHERE status='succeeded'").get().n>0);
  assert.equal(db.prepare('SELECT recording_state FROM runs').get().recording_state,'complete');db.close();
 } finally {server.close();}
});

test('final threshold failure returns nonzero while fully persisted recording stays complete', {skip: !process.env.K6_SQLITE_BINARY},async() => {
 const {server,url}=await mockServer();const dir=await temporary();
 try {
  const cfg=await configuration(dir,url),output=path.join(dir,'fixtures');await fixtures(cfg,output);
  const config={services:{router:url,modular_pm:`${url}/v2`},load:{total_rps:2,duration_seconds:1},
   payment:{amount:100,currency:'USD',card:{card_number:'4242424242424242',card_exp_month:'10',card_exp_year:'35',card_cvc:'123'}},
   scenarios:[{name:'guest',merchant_path:'non_modular',scenario:'guest',weight:100}],thresholds:{http_req_failed:['rate<0']}};
  const configPath=path.join(dir,'load.json');await writeFile(configPath,JSON.stringify(config));
  const result=await load(configPath,output,path.join(dir,'run'),process.env.K6_SQLITE_BINARY);
  assert.equal(result.exitCode,99);
  const db=new DatabaseSync(result.database,{readOnly:true});
  const run=db.prepare('SELECT recording_state,enqueued,persisted FROM runs').get();
  assert.equal(run.recording_state,'complete');assert.equal(run.enqueued,run.persisted);db.close();
 } finally {server.close();}
});

test('native capture preserves non-2xx bodies and tolerates malformed entity JSON', {skip: !process.env.K6_SQLITE_BINARY},async()=>{
 const {server,state,url}=await mockServer();const dir=await temporary();
 try {
  const cfg=await configuration(dir,url),fixtureOutput=path.join(dir,'fixtures');await fixtures(cfg,fixtureOutput);
  const config={services:{router:url,modular_pm:`${url}/v2`},load:{total_rps:4,duration_seconds:1},
   payment:{amount:100,currency:'USD',card:{card_number:'4242424242424242'}},
   scenarios:[{name:'customer_error',scenario:'cit_off_session',merchant_path:'non_modular',weight:100}]};
  const file=path.join(dir,'load.json');await writeFile(file,JSON.stringify(config));
  for(const mode of ['errorCustomers','malformedCustomers']) {
   state.errorCustomers=mode==='errorCustomers';state.malformedCustomers=mode==='malformedCustomers';
   const result=await load(file,fixtureOutput,path.join(dir,mode),process.env.K6_SQLITE_BINARY);
   assert.equal(result.exitCode,0);
   const db=new DatabaseSync(result.database,{readOnly:true});
   const events=db.prepare('SELECT * FROM request_events').all();assert.ok(events.length>=4);
   for(const event of events) {
    assert.equal(event.api_status_code,mode==='errorCustomers'?422:200);
    assert.equal(event.message,mode==='errorCustomers'?'invalid customer':'invalid_json_response');
    if(mode==='errorCustomers') assert.match(event.error_body,/invalid customer/);
    assert.ok(event.merchant_reference_id);assert.equal(event.customer_id,null);
   }
   assert.equal(db.prepare('SELECT COUNT(*) n FROM customers').get().n,0);db.close();
  }
 } finally {server.close();}
});

test('Superposition refresh countdown precedes final readiness verification',async()=>{
 const {server,url}=await mockServer(),dir=await temporary();
 try{
  const file=await configuration(dir,url),cfg=JSON.parse(await readFile(file,'utf8'));cfg.superposition.refresh_interval_seconds=1;cfg.superposition.poll_interval_seconds=.25;await writeFile(file,JSON.stringify(cfg));
  const updates=[];await fixtures(file,path.join(dir,'fixtures'),{onProgress:value=>updates.push(structuredClone(value))});
  const waiting=updates.filter(s=>s.superposition.status==='waiting');assert.equal(waiting[0].superposition.remainingSeconds,1);assert.equal(waiting.at(-1).superposition.remainingSeconds,0);assert.ok(waiting.length>=4);
  assert.ok(updates.findIndex(s=>s.superposition.status==='verifying')>updates.findIndex(s=>s.superposition.status==='waiting'));assert.equal(updates.at(-1).stage,'ready');
 }finally{server.close();}
});

test('controlled smoke counts starts before delayed responses and preserves failed checks', {skip:!process.env.K6_SQLITE_BINARY},async()=>{
 const {server,state,url}=await mockServer(),dir=await temporary(),oldControl=process.env.SQLITE_RECORDER_CONTROL_FILE,oldProgress=process.env.SQLITE_RECORDER_PROGRESS_FILE,oldToken=process.env.SQLITE_RECORDER_CONTROL_TOKEN;
 try{
  const fixturePath=path.join(dir,'fixtures');await fixtures(await configuration(dir,url),fixturePath);
  const config={services:{router:url,modular_pm:`${url}/v2`},load:{total_rps:2,duration_seconds:3},payment:{amount:100,currency:'USD',card:{card_number:'4242424242424242'}},scenarios:[{name:'guest',scenario:'guest',merchant_path:'non_modular',weight:100}]},file=path.join(dir,'load.json');await writeFile(file,JSON.stringify(config));
  const output=path.join(dir,'delayed');process.env.SQLITE_RECORDER_CONTROL_FILE=path.join(output,'control.json');process.env.SQLITE_RECORDER_PROGRESS_FILE=path.join(output,'progress.json');state.delayPayments=4000;process.env.SQLITE_RECORDER_CONTROL_TOKEN='delayed-test-token';
  const pending=load(file,fixturePath,output,process.env.K6_SQLITE_BINARY,{recording:false,telemetry:true});let observed=false;
  for(let attempt=0;attempt<80;attempt++){
   const p=JSON.parse(await readFile(process.env.SQLITE_RECORDER_PROGRESS_FILE,'utf8').catch(()=>'{}'));
   if(p.control?.started_flows>=2){assert.equal(p.flows.guest.successes,0);assert.equal(p.control.flow_starts.guest,p.control.started_flows);assert.equal(p.control.in_flight,p.control.started_flows);observed=true;break;}
   await new Promise(resolve=>setTimeout(resolve,50));
  }
  const result=await pending;assert.ok(observed,'admissions must be visible while HTTP is blocked');assert.equal(result.exitCode,0);
  const final=JSON.parse(await readFile(process.env.SQLITE_RECORDER_PROGRESS_FILE,'utf8'));assert.equal(final.control.state,'completed');assert.equal(final.control.started_flows,6);assert.equal(final.flows.guest.successes,6);assert.equal(final.control.in_flight,0);
  await assert.rejects(readFile(path.join(output,'results.sqlite')),error=>error.code==='ENOENT');
  const metrics=async directory=>JSON.parse(await readFile(path.join(directory,'summary.json'),'utf8')).metrics;
  const summary=await metrics(output);assert.ok(summary.http_reqs);for(const name of ['data_sent','data_received','grpc_req_duration'])assert.equal(summary[name],undefined);
  state.delayPayments=0;config.thresholds={http_req_failed:['rate<0']};await writeFile(file,JSON.stringify(config));const failedOutput=path.join(dir,'failed');process.env.SQLITE_RECORDER_CONTROL_FILE=path.join(failedOutput,'control.json');process.env.SQLITE_RECORDER_PROGRESS_FILE=path.join(failedOutput,'progress.json');
  assert.equal((await load(file,fixturePath,failedOutput,process.env.K6_SQLITE_BINARY,{recording:false,telemetry:true})).exitCode,99);
  config.load.duration_seconds=1;config.thresholds={data_sent:['count<1']};await writeFile(file,JSON.stringify(config));const bytesOutput=path.join(dir,'bytes');process.env.SQLITE_RECORDER_CONTROL_FILE=path.join(bytesOutput,'control.json');process.env.SQLITE_RECORDER_PROGRESS_FILE=path.join(bytesOutput,'progress.json');
  assert.equal((await load(file,fixturePath,bytesOutput,process.env.K6_SQLITE_BINARY,{recording:false,telemetry:true})).exitCode,99);assert.ok((await metrics(bytesOutput)).data_sent);
 }finally{server.close();if(oldControl==null)delete process.env.SQLITE_RECORDER_CONTROL_FILE;else process.env.SQLITE_RECORDER_CONTROL_FILE=oldControl;if(oldProgress==null)delete process.env.SQLITE_RECORDER_PROGRESS_FILE;else process.env.SQLITE_RECORDER_PROGRESS_FILE=oldProgress;if(oldToken==null)delete process.env.SQLITE_RECORDER_CONTROL_TOKEN;else process.env.SQLITE_RECORDER_CONTROL_TOKEN=oldToken;}
});

test('multi-connector fixture -> explicit routing -> recorder -> telemetry -> results', {skip:!process.env.K6_SQLITE_BINARY},async()=>{
 const {server,url,state}=await mockServer();const dir=await temporary();
 state.requireBrowserInfo=true;
 try{
  const plan={mode:'real',mix:[{connector:'stripe',weight:70},{connector:'adyen',weight:30}]};
  const cfg=await configuration(dir,url,{connectorPlan:plan}),fixturePath=path.join(dir,'fixtures');
  const accounts=['stripe','adyen'].map(connector_name=>({connector_name,connector_account_details:{auth_type:'HeaderKey',api_key:'secret-fixture-only'},business_country:'US',business_label:'default',test_mode:true}));
  await fixtures(cfg,fixturePath,{connectorAccounts:accounts});
  const merchants=JSON.parse(await readFile(path.join(fixturePath,'merchants.json'),'utf8'));assert.equal(merchants.length,2);
  for(const merchant of merchants)assert.deepEqual(Object.keys(merchant.connector_accounts).sort(),['adyen','stripe']);
  const keys=state.keys;await fixtures(cfg,fixturePath,{connectorAccounts:accounts});assert.equal(state.keys,keys);
  const config={connectors:plan,services:{router:url,modular_pm:`${url}/v2`},load:{total_rps:20,duration_seconds:2},payment:{amount:100,currency:'USD',card:{card_number:'4242424242424242',card_exp_month:'10',card_exp_year:'35',card_cvc:'123'}},scenarios:[{name:'guest',scenario:'guest',merchant_path:'modular',weight:100}]};
  const file=path.join(dir,'load.json');await writeFile(file,JSON.stringify(config));const output=path.join(dir,'run');const oldProgress=process.env.SQLITE_RECORDER_PROGRESS_FILE;process.env.SQLITE_RECORDER_PROGRESS_FILE=path.join(output,'progress.json');let result;try{result=await load(file,fixturePath,output,process.env.K6_SQLITE_BINARY);}finally{if(oldProgress===undefined)delete process.env.SQLITE_RECORDER_PROGRESS_FILE;else process.env.SQLITE_RECORDER_PROGRESS_FILE=oldProgress;}assert.equal(result.exitCode,0);
  const db=new DatabaseSync(result.database,{readOnly:true});
  const captured=db.prepare("SELECT requested_connector,connector,selected_connector_account,merchant_connector_id,server_latency_ms,latency_ms FROM request_events WHERE operation='payment_confirm'").all();
  assert.ok(captured.length>=38);assert.ok(captured.every(r=>r.requested_connector===r.connector&&r.selected_connector_account===r.merchant_connector_id&&r.server_latency_ms===12));assert.equal(new Set(captured.map(r=>r.connector)).size,2);db.close();
  const {connectorResults}=await import('../../../console/server/connector-results.mjs');const tally=connectorResults(output,plan);assert.equal(tally.rows.length,2);assert.equal(tally.unattributedConfirmations,0);assert.equal(tally.rows.reduce((s,r)=>s+r.confirmations,0),captured.length);
  const progress=JSON.parse(await readFile(path.join(output,'progress.json'),'utf8'));assert.ok(progress.connectors.stripe.confirmed>0);assert.ok(progress.connectors.adyen.confirmed>0);
  const artifacts=await Promise.all(['config.json','load-config.json','summary.json'].map(name=>readFile(path.join(output,name),'utf8').catch(()=>'')));assert.ok(artifacts.every(s=>!s.includes('secret-fixture-only')));
 }finally{server.close();}
});

test('multi-connector setup resumes a partly-created merchant without duplicate accounts',async()=>{
 const {server,url,state}=await mockServer();const dir=await temporary();
 try{
  const file=await configuration(dir,url),output=path.join(dir,'fixtures');
  const accounts=['stripe','adyen'].map(connector_name=>({connector_name,connector_account_details:{auth_type:'HeaderKey',api_key:'fixture-credential'},business_country:'US',business_label:'default'}));
  state.failConnectorName='adyen';await assert.rejects(()=>fixtures(file,output,{connectorAccounts:accounts}));const keys=state.keys;
  for(const rows of state.connectors.values())assert.equal(rows.length,1);
  state.failConnectorName=null;await fixtures(file,output,{connectorAccounts:accounts.map(c=>({...c,connector_account_details:{auth_type:'HeaderKey',api_key:'corrected-credential'}}))});
  assert.equal(state.keys,keys);for(const rows of state.connectors.values())assert.equal(rows.length,2);
  const manifest=JSON.parse(await readFile(path.join(output,'manifest.json'),'utf8'));assert.equal(manifest.state,'ready');
 }finally{server.close();}
});

test('console credential accounts use the merchant business details, including saved fixture retries',async()=>{
 const {provisionConnectorAccounts,resolveConnectorAccounts,connectorSecretStore}=await import('../../../console/server/connector-fixtures.mjs');
 const {server,url}=await mockServer(),dir=await temporary();
 try{
  const plan={mode:'real',mix:[{connector:'stripe',weight:100}]};
  const refs=provisionConnectorAccounts(plan,{stripe:{credentials:{api_key:'fixture-test-key'}}},dir);
  const accounts=resolveConnectorAccounts(refs,dir);
  await fixtures(await configuration(dir,url,{merchant_count:1}),path.join(dir,'fixtures'),{connectorAccounts:accounts});
  const legacy=[{connector:'stripe',credentialRef:connectorSecretStore(dir).put({...accounts[0],business_label:'loadtest'})}];
  assert.equal(resolveConnectorAccounts(legacy,dir)[0].business_label,'default');
 }finally{server.close();}
});

test('load reports spawn errors and fast exits while writing the console PID file', {
 skip: process.platform === 'win32', timeout: 10000
},async()=>{
 const {server,url}=await mockServer(),dir=await temporary();
 const output=path.join(dir,'fixtures'),config=path.join(dir,'load.json');
 try{await fixtures(await configuration(dir,url),output);}
 finally{server.close();}
 await writeFile(config,JSON.stringify({services:{router:url},load:{total_rps:1}}));
 const previous=process.env.K6_PID_FILE;
 const signals=['SIGINT','SIGTERM'];
 const listeners=()=>signals.map(signal=>process.listenerCount(signal));
 const before=listeners();
 try{
  process.env.K6_PID_FILE=path.join(dir,'k6-pid.json');
  const binary=path.join(dir,'fake-k6');
  await writeFile(binary,'#!/bin/sh\nexit 7\n',{mode:0o600});
  await assert.rejects(load(config,output,path.join(dir,'failed'),binary),{code:'EACCES'});
  assert.deepEqual(listeners(),before);
  await assert.rejects(readFile(process.env.K6_PID_FILE),{code:'ENOENT'});
  await chmod(binary,0o700);
  const result=await load(config,output,path.join(dir,'fast'),binary,{recording:false});
  assert.equal(result.exitCode,7);
  assert.ok(JSON.parse(await readFile(process.env.K6_PID_FILE,'utf8')).pid>0);
  assert.deepEqual(listeners(),before);

  process.env.K6_PID_FILE=path.join(dir,'missing','pid.json');
  await assert.rejects(load(config,output,path.join(dir,'no-pid'),binary,{recording:false}),{code:'ENOENT'});
  assert.deepEqual(listeners(),before);
 }finally{
  if(previous===undefined)delete process.env.K6_PID_FILE;
  else process.env.K6_PID_FILE=previous;
 }
});
