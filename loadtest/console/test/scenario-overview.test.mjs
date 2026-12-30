import assert from 'node:assert/strict';
import test from 'node:test';
import {scenarioOverview,stageClock} from '../src/scenario-overview.mjs';

test('a fault on a constant load shows its planned start and does not imply a recovery time',()=>{
  const hold=duration=>({target_rps:5,duration_seconds:duration});
  const load={start_rps:5,stages:[hold(60),{...hold(1),fault:{targetId:'db',action:'failover'}},hold(239)]};
  const result=scenarioOverview({load},[{id:'db',label:'Primary DB',adapter:'gcp-alloydb',environment:'gcp'}]);
  assert.deepEqual(result.steps.map(s=>[stageClock(s.at),s.label]),[['00:00','Hold 5 TPS'],['01:00','Primary DB failover'],['05:00','End load']]);
  assert.deepEqual(result.providers,['GCP AlloyDB']);
  assert.equal(result.faults,1);
});

test('keeps a hold after a ramp and renders unmapped fault IDs',()=>{
  const load={start_rps:5,stages:[{target_rps:10,duration_seconds:60},{target_rps:10,duration_seconds:60,fault:{targetId:'vault',action:'outage'}}]};
  assert.deepEqual(scenarioOverview({load},[]).steps.map(s=>s.label),['Ramp to 10 TPS','Hold 10 TPS · vault outage · 1 min','End load']);
});
