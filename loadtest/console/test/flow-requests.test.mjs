import test from 'node:test';
import assert from 'node:assert/strict';
import {flowSteps,stepBody,renderBody,validateFlowRequests,editedSteps,hasRequestTemplates,flowFixtureInputs,missingInputs,takeFixtureInputs} from '../src/flow-requests.mjs';
import {flowCatalog,flowAvailable} from '../src/flow-catalog.mjs';

const card={card_number:'4242424242424242',card_exp_month:'10',card_exp_year:'35',card_holder_name:'Load Test',card_cvc:'123'};
const acceptance={acceptance_type:'online',accepted_at:'2026-12-04T00:00:00.000Z',online:{ip_address:'127.0.0.1',user_agent:'k6-scenario-mix'}};
const values={amount:1000,currency:'USD',profile_id:'pro_1',session_expiry:900,description:'scenario-mix modular:guest',customer_reference:'customer_mix_x',
  customer_id:'cus_1',payment_id:'pay_1',client_secret:'pay_1_secret',payment_token:'tok_1',card,customer_acceptance:acceptance,wallets:[],return_url:'https://example.com'};
const render=(type,id,requests)=>renderBody(stepBody({scenario:type,requests},id),values);

// Bodies k6 built before templates (scenario-mix.js paymentCreateBody, the
// customer and session calls, and the token confirm). Templates must match.
const create=(extra={})=>({amount:1000,currency:'USD',confirm:false,capture_method:'automatic',profile_id:'pro_1',session_expiry:900,description:'scenario-mix modular:guest',...extra});

test('every flow that can run is built from templates, in the order k6 calls them',()=>{
  for(const [type] of flowCatalog.filter(([type])=>flowAvailable(type)))assert.ok(hasRequestTemplates(type),type);
  assert.deepEqual(flowSteps('guest').map(s=>s.id),['pm_session_create','payment_create','pm_session_confirm','payment_confirm']);
  assert.deepEqual(flowSteps('cit_off_session').map(s=>s.id),['customer_create','pm_session_create','payment_create','pm_session_confirm','payment_confirm']);
  assert.deepEqual(flowSteps('sdk_checkout').map(s=>s.id),['pm_session_create','payment_create','payment_method_list','session','eligibility','pm_session_confirm','payment_confirm']);
  assert.deepEqual(flowSteps('nt_mit_ntid').map(s=>s.id),['customer_create','payment_confirm']);
  assert.deepEqual(flowSteps('nt_cit_cryptogram').map(s=>s.id),['payment_create','payment_confirm']);
  assert.equal(flowSteps('mit'),null);
});

test('default bodies match what k6 sent before templates',()=>{
  assert.deepEqual(render('cit_on_session','customer_create'),{merchant_reference_id:'customer_mix_x',name:'Loadtest User',phone:'6168205362',email:'customer_mix_x@example.com',phone_country_code:'+1'});
  assert.deepEqual(render('guest','pm_session_create'),{expires_in:900,storage_type:'volatile'});
  assert.deepEqual(render('cit_off_session','pm_session_create'),{customer_id:'cus_1',expires_in:900,storage_type:'persistent'});
  assert.deepEqual(render('ptv_on_session','pm_session_create'),{customer_id:'cus_1',expires_in:900,storage_type:'volatile'});
  assert.deepEqual(render('guest','payment_create'),create());
  assert.deepEqual(render('cit_off_session','payment_create'),create({customer_id:'cus_1',setup_future_usage:'off_session'}));
  assert.deepEqual(render('guest','pm_session_confirm'),{payment_method_data:{card},payment_method_type:'card',payment_method_subtype:'credit'});
  assert.deepEqual(render('cit_on_session','pm_session_confirm'),{payment_method_data:{card},payment_method_type:'card',payment_method_subtype:'credit',customer_acceptance:acceptance});
  assert.deepEqual(render('guest','payment_confirm'),{payment_token:'tok_1',payment_method:'card',payment_method_type:'credit'});
  assert.deepEqual(render('ptv_off_session','payment_confirm'),{payment_token:'tok_1',payment_method:'card',payment_method_type:'credit',setup_future_usage:'off_session',customer_acceptance:acceptance});
  assert.deepEqual(render('sdk_checkout','session'),{payment_id:'pay_1',client_secret:'pay_1_secret',wallets:[]});
  assert.deepEqual(render('sdk_checkout','eligibility'),{payment_method_type:'card',payment_method_subtype:'credit',payment_method_data:{card}});
  assert.equal(stepBody({scenario:'sdk_checkout'},'payment_method_list'),null);
});

const tokenValues={network_token:'4895370012003478',token_exp_month:'12',token_exp_year:'30',card_network:'Visa',network_transaction_id:'016150703802094',token_cryptogram:'AgAAAAAAAIR8CQrXcIhbQAAAAAA=',eci:'05'};

// Network-token bodies with the values typed in, as on the Fixtures page.
const typedMit=()=>{const body=stepBody({scenario:'nt_mit_ntid'},'payment_confirm');Object.assign(body.recurring_details.data,{network_token:'4895370012003478',token_exp_month:'12',token_exp_year:'30',card_network:'Visa',network_transaction_id:'016150703802094'});return body;};
const typedCit=()=>{const body=stepBody({scenario:'nt_cit_cryptogram'},'payment_confirm');Object.assign(body.payment_method_data.network_token,{network_token:'4895370012003478',token_exp_month:'12',token_exp_year:'30',token_cryptogram:'AgAAAAAAAIR8CQrXcIhbQAAAAAA=',card_network:'Visa',eci:'05'});return body;};

test('network-token fields start with the RAFT test values, and empty ones are listed until typed in',()=>{
  assert.deepEqual(flowFixtureInputs('nt_mit_ntid').map(i=>i.name),['network_token','token_exp_month','token_exp_year','card_network','network_transaction_id']);
  assert.deepEqual(flowFixtureInputs('guest'),[]);
  assert.deepEqual(missingInputs({scenario:'nt_cit_cryptogram'}).map(m=>m.name),['token_cryptogram','eci']);
  assert.deepEqual(missingInputs({scenario:'nt_mit_ntid'}),[]);
  const prefilled=takeFixtureInputs({scenario:'nt_mit_ntid'});
  assert.deepEqual(Object.keys(prefilled.values),['network_token','token_exp_month','token_exp_year','card_network','network_transaction_id']);
  assert.equal(prefilled.requests.payment_confirm.recurring_details.data.network_token,'{{network_token}}');
  assert.deepEqual(missingInputs({scenario:'nt_mit_ntid',requests:{payment_confirm:typedMit()}}),[]);
  assert.deepEqual(missingInputs({scenario:'guest'}),[]);
  // A placeholder of its own name is not a value.
  const placeholder=typedMit();placeholder.recurring_details.data.network_token='{{network_token}}';
  assert.deepEqual(missingInputs({scenario:'nt_mit_ntid',requests:{payment_confirm:placeholder}}).map(m=>m.name),['network_token']);
});

test('typed-in values move out of the body, which then renders them back for k6',()=>{
  const taken=takeFixtureInputs({scenario:'nt_mit_ntid',requests:{payment_confirm:typedMit()}});
  assert.deepEqual(taken.missing,[]);
  assert.equal(taken.values.network_token,'4895370012003478');
  assert.equal(taken.requests.payment_confirm.recurring_details.data.network_token,'{{network_token}}');
  assert.ok(!JSON.stringify(taken.requests).includes('4895370012003478'),'the saved body keeps a placeholder only');
  const sent=renderBody(stepBody({scenario:'nt_mit_ntid',requests:taken.requests},'payment_confirm'),{...values,...taken.values});
  assert.deepEqual(sent.recurring_details,{type:'network_transaction_id_and_network_token_details',data:{network_token:'4895370012003478',token_exp_month:'12',token_exp_year:'30',card_network:'Visa',network_transaction_id:'016150703802094'}});
  assert.equal(sent.confirm,true);assert.equal(sent.off_session,true);assert.equal(sent.customer_id,'cus_1');assert.equal(sent.return_url,'https://example.com');
  const cit=takeFixtureInputs({scenario:'nt_cit_cryptogram',requests:{payment_confirm:typedCit()}});
  assert.deepEqual(renderBody(cit.requests.payment_confirm,{...values,...cit.values}),typedCit());
  assert.deepEqual(takeFixtureInputs({scenario:'nt_cit_cryptogram'}).missing.map(m=>m.name),['token_cryptogram','eci']);
});

test('linking fields in network-token bodies cannot change',()=>{
  const body=typedMit();body.recurring_details.type='card';
  assert.throws(()=>validateFlowRequests({name:'mit',scenario:'nt_mit_ntid',requests:{payment_confirm:body}}),/keep recurring_details.type as/);
  assert.ok(validateFlowRequests({name:'mit',scenario:'nt_mit_ntid',requests:{payment_confirm:typedMit()}}).payment_confirm);
});

test('saving keeps real edits, drops unchanged or stale ones, and protects linking fields',()=>{
  const guest=body=>({name:'guest',scenario:'guest',requests:{payment_confirm:body}});
  const confirm=stepBody({scenario:'guest'},'payment_confirm');
  assert.equal(validateFlowRequests(guest(confirm)),undefined,'an unchanged body is not an edit');
  assert.deepEqual(validateFlowRequests(guest({...confirm,metadata:{run:'{{description}}'}})),{payment_confirm:{...confirm,metadata:{run:'{{description}}'}}});
  assert.equal(validateFlowRequests({name:'guest',scenario:'guest',requests:{customer_create:{a:1}}}),undefined,'steps of another flow type are dropped');
  assert.throws(()=>validateFlowRequests(guest({...confirm,payment_token:'fixed'})),/keep payment_token as "\{\{payment_token\}\}"/);
  assert.throws(()=>validateFlowRequests(guest({...confirm,note:'{{nope}}'})),/\{\{nope\}\} is not a run value/);
  assert.throws(()=>validateFlowRequests(guest([])),/must be a JSON object/);
  const create=stepBody({scenario:'guest'},'payment_create');
  assert.throws(()=>validateFlowRequests({name:'guest',scenario:'guest',requests:{payment_create:{...create,confirm:true}}}),/keep confirm as false/);
  assert.deepEqual(editedSteps({scenario:'guest',requests:{payment_confirm:{}}}),['payment_confirm']);
});

test('fixture creation needs the values, stores them encrypted with the set, and runs get them back',async()=>{
  const {mkdtempSync,readdirSync,readFileSync}=await import('node:fs');const {tmpdir}=await import('node:os');const path=await import('node:path');
  const {prepareFixtureRequests,saveFixtureRequests,readFixtureInputs,fixtureInputNames,assertFixtureInputs,withFixtureRequests}=await import('../server/fixture-inputs.mjs');
  const root=mkdtempSync(path.join(tmpdir(),'fixture-inputs-')),set=path.join(root,'set');
  const mix=[{name:'guest',scenario:'guest',weight:50},{name:'cit',scenario:'nt_cit_cryptogram',weight:50},{name:'idle',scenario:'nt_mit_ntid',weight:0}];
  assert.throws(()=>prepareFixtureRequests(mix,{}),e=>e.status===400&&e.message==='Fill in token_cryptogram, eci in Network token · CIT (cryptogram) · POST /payments/{payment_id}/confirm under Requests');
  assert.throws(()=>assertFixtureInputs(mix,set),e=>e.status===409&&/no network-token values for Network token · CIT/.test(e.message));
  const prepared=prepareFixtureRequests(mix,{cit:{payment_confirm:typedCit()}});
  assert.deepEqual(Object.keys(prepared.inputs),['cit','idle'],'a flow without traffic keeps its pre-filled test values');
  saveFixtureRequests(set,prepared,root);
  assert.deepEqual(fixtureInputNames(set),{cit:['network_token','token_exp_month','token_exp_year','token_cryptogram','card_network','eci'],idle:['network_token','token_exp_month','token_exp_year','card_network','network_transaction_id']});
  assertFixtureInputs(mix,set);
  const onDisk=['fixture-requests.json','fixture-inputs.json'].map(f=>readFileSync(path.join(set,f),'utf8')).join('')+readdirSync(path.join(root,'connector-secrets')).filter(f=>f!=='key').map(f=>readFileSync(path.join(root,'connector-secrets',f),'utf8')).join('');
  assert.ok(!onDisk.includes('4895370012003478')&&!onDisk.includes('AgAAAAAAAIR8'),'only placeholders and ciphertext are on disk');
  assert.equal(readFixtureInputs(set,root).cit.token_cryptogram,'AgAAAAAAAIR8CQrXcIhbQAAAAAA=');
  assert.equal(withFixtureRequests(mix,set)[1].requests.payment_confirm.payment_method_data.network_token.network_token,'{{network_token}}');
  assert.equal(readFixtureInputs(path.join(root,'other'),root),null);
});

test('request edits are kept with the fixture set and replace any scenario edits at run time',async()=>{
  const {mkdtempSync}=await import('node:fs');const {tmpdir}=await import('node:os');const path=await import('node:path');
  const {prepareFixtureRequests,saveFixtureRequests,withFixtureRequests}=await import('../server/fixture-inputs.mjs');
  const root=mkdtempSync(path.join(tmpdir(),'fixture-requests-')),set=path.join(root,'set');
  const mix=[{name:'guest',scenario:'guest',weight:50},{name:'other',scenario:'cit_on_session',weight:50}];
  const confirm=stepBody({scenario:'guest'},'payment_confirm'),edited={...confirm,metadata:{run:'{{description}}'}};
  const prepared=prepareFixtureRequests(mix,{guest:{payment_confirm:edited},other:{customer_create:stepBody({scenario:'cit_on_session'},'customer_create')},gone:{payment_confirm:{}}});
  assert.deepEqual(prepared,{requests:{guest:{payment_confirm:edited}},inputs:{}},'unchanged bodies and unknown flows are dropped');
  assert.throws(()=>prepareFixtureRequests(mix,{guest:{payment_confirm:{...confirm,payment_token:'x'}}}),e=>e.status===400&&/keep payment_token/.test(e.message));
  assert.deepEqual(prepareFixtureRequests(mix,undefined),{requests:{},inputs:{}});
  saveFixtureRequests(set,prepared,root);
  const run=withFixtureRequests([{...mix[0],requests:{pm_session_create:{}}},mix[1]],set);
  assert.deepEqual(run[0].requests,{payment_confirm:edited});
  assert.equal('requests' in run[1],false);
  assert.deepEqual(withFixtureRequests(mix,path.join(set,'none')),mix,'a set without edits sends the defaults');
});
