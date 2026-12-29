import test from 'node:test';
import assert from 'node:assert/strict';
import {evaluateScenarioChecks,flowNameOf} from '../server/scenario-checks.mjs';
import {defaultResultsLimits} from '../src/results-limits.mjs';
import {flowBreakdown} from '../src/flow-breakdown.mjs';
import {resultCards} from '../src/run-result-cards.mjs';
import {metricHelp} from '../src/metric-help.mjs';

const start=0,end=60000;
const scenarios=[{name:'guest',scenario:'guest',weight:60},{name:'sdk_checkout',scenario:'sdk_checkout',weight:40}];
const baseConfig={resultsLimits:{...defaultResultsLimits},faultPlan:[{index:1,target:{id:'vault',label:'Card vault',serviceType:'card-vault'}}],
  load:{start_rps:5,stages:[{target_rps:5,duration_seconds:20},{target_rps:5,duration_seconds:10,fault:{targetId:'vault',action:'outage'}},{target_rps:5,duration_seconds:30}]}};
const events=[{at:20000,kind:'scheduled_fault',message:'scheduled step 2'},{at:20000,kind:'fault_requested'},{at:21000,kind:'fault_started'},{at:29000,kind:'fault_restore'},{at:30000,kind:'fault_restored'}];
const outage=at=>at>=21000&&at<30000;
// 60% guest (50 ms), 40% SDK checkout (80 ms). SDK needs the vault, so it fails during the outage.
const requests=Array.from({length:300},(_,i)=>{
  const at=100+i*200,flow=i%5<3?'guest':'sdk_checkout',failed=flow==='sdk_checkout'&&outage(at);
  return {flow_id:`run:2026:${flow}:1:${i}`,observed_at:at,latency_ms:10,operation:'payment_confirm',api_status_code:failed?500:200,status:failed?'failed':'succeeded',server_latency_ms:flow==='guest'?50:80};
});
const flows=requests.map(r=>({flow_id:r.flow_id,at:r.observed_at,startedAt:r.observed_at-10,success:r.api_status_code===200?1:0}));
const reconciled={recordingState:'complete',total:300,expected:300,missing:0};
const evaluate=(config,changes={})=>evaluateScenarioChecks({...changes,config,recording:{run_id:'run',started_at:start,ended_at:end,recording_state:'complete'},events,
  samples:Array.from({length:61},(_,i)=>({at:start+i*1000,active:i})),requests,flows,jobStatus:'complete'});
const find=(checks,id)=>checks.find(c=>c.id===id);
const byName=check=>Object.fromEntries(check.byFlow.map(f=>[f.name,f]));

test('flow names come from the scenario segment of flow ids, even when run ids contain colons',()=>{
  assert.equal(flowNameOf('run:2026:guest:3:17'),'guest');
  assert.equal(flowNameOf(null),null);
});

test('each check is recomputed per flow and per-flow counts add up to the aggregate',()=>{
  const result=evaluate({...baseConfig,scenarios});
  const p99=byName(find(result.steady.checks,'p99'));
  assert.equal(p99.guest.actual,50);assert.equal(p99.sdk_checkout.actual,80);
  assert.equal(p99.guest.label,'Guest payment');assert.equal(p99.sdk_checkout.label,'SDK checkout');
  assert.ok(p99.guest.samples>0&&p99.sdk_checkout.samples>0);
  assert.equal(p99.guest.samples+p99.sdk_checkout.samples,find(result.steady.checks,'p99').samples);
  for(const group of result.groups.filter(g=>g.kind!=='integrity'))for(const check of group.checks.filter(c=>['completed','failed','failed-creation'].includes(c.id)&&c.actual!=null)){
    assert.equal(check.byFlow.reduce((sum,f)=>sum+f.actual,0),check.actual,`${group.id} ${check.id}`);
  }
  const failed=byName(find(result.groups.find(g=>g.kind==='fault').checks,'failed'));
  assert.equal(failed.guest.actual,0);assert.ok(failed.sdk_checkout.actual>0);
  const throughput=byName(find(result.steady.checks,'throughput'));
  assert.ok(Math.abs(throughput.guest.actual-100)<5&&Math.abs(throughput.sdk_checkout.actual-100)<5,'offered work is split by flow weight');
});

test('run-wide facts are not split and completion keeps outage confirmations apart per flow',()=>{
  const result=evaluate({...baseConfig,scenarios});
  const fault=result.groups.find(g=>g.kind==='fault');
  assert.equal(find(fault.checks,'recovery').byFlow,undefined);
  assert.equal(find(result.groups.find(g=>g.kind==='integrity').checks,'lost').byFlow,undefined);
  const completion=byName(result.completion.check);
  assert.equal(completion.guest.parts[0]+completion.sdk_checkout.parts[0],result.completion.successful);
  assert.equal(completion.guest.parts[1]+completion.sdk_checkout.parts[1],result.completion.expected);
  assert.equal(completion.guest.outageFailures,0);assert.ok(completion.sdk_checkout.outageFailures>0);
  const normal=result.states.find(s=>s.state==='normal');
  assert.deepEqual(normal.flows.map(f=>[f.name,f.p99]),[['guest',50],['sdk_checkout',80]]);
});

test('single-flow runs carry no flow breakdown',()=>{
  const result=evaluate({...baseConfig,scenarios:[scenarios[0]]});
  assert.ok(result.steady.checks.every(c=>c.byFlow===undefined));
  assert.equal(result.completion.check.byFlow,undefined);
  assert.ok(result.states.every(s=>s.flows===undefined));
});

test('breakdowns flag flows past the limit and thin tail samples without changing the verdict',()=>{
  const check={id:'p99',label:'Server-side latency · p99',unit:'ms',comparison:'≤',limit:300,outcome:'pass',
    byFlow:[{name:'a',label:'A',actual:120,samples:500},{name:'b',label:'B',actual:340,samples:40}]};
  const view=flowBreakdown(check);
  assert.deepEqual(view.rows.map(r=>[r.label,r.value,r.breach,r.lowSample]),[['A','120 ms',false,false],['B','340 ms',true,true]]);
  assert.ok(flowBreakdown({...check,limit:null}).rows.every(r=>!r.breach));
  assert.equal(view.rows[0].detail,'500 payments');assert.equal(flowBreakdown({...check,id:'drift',unit:'%',limit:10}).rows[1].detail,'40 payments');assert.equal(view.limitLabel,'≤ 300 ms');
  assert.equal(flowBreakdown({...check,byFlow:[check.byFlow[0]]}),null);
  assert.ok(view.rows.every(r=>!('outcome' in r)));
});

test('cards attach flow breakdowns and help text; recovery time shows the outage error rate per flow',()=>{
  const result=evaluate({...baseConfig,scenarios},{reconciliation:reconciled});
  const cards=resultCards(result);
  const steady=cards.find(c=>c.title==='Steady-load performance');
  assert.ok(steady.help);
  assert.ok(steady.metrics.every(m=>m.flows&&m.help));
  const vault=cards.find(c=>c.title==='Card vault interruption');
  const recovery=vault.metrics.find(m=>m.id==='recovery');
  assert.match(recovery.flows.title,/HTTP errors during the outage/);
  assert.deepEqual(recovery.flows.rows.map(r=>r.label),['Guest payment','SDK checkout']);
  assert.equal(recovery.flows.rows.find(r=>r.label==='Guest payment').value,'0%');
  assert.notEqual(recovery.flows.rows.find(r=>r.label==='SDK checkout').value,'0%');
});

test('help text states the window and the saved pass rule',()=>{
  assert.match(metricHelp({id:'p99',limit:300,unit:'ms',comparison:'≤',outcome:'pass',source:'steady'},{settlingSeconds:10}),/x-hs-latency.*first 10s.*Pass when ≤ 300 ms\./s);
  assert.match(metricHelp({id:'throughput',limit:97,unit:'%',comparison:'≥',outcome:'pass',source:'recovery-1'},{settlingSeconds:10}),/Over 100% is normal/);
  assert.doesNotMatch(metricHelp({id:'tps',limit:null,unit:'TPS',outcome:'recorded'}),/Pass when/);
  assert.match(metricHelp({id:'recovery',label:'Database availability restored after outage',limit:60,unit:'s',comparison:'≤',outcome:'pass'}),/SQL probe/);
});
