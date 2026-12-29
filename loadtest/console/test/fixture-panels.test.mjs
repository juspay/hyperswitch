import test from 'node:test';import assert from 'node:assert/strict';
import {mkdtempSync} from 'node:fs';import {tmpdir} from 'node:os';import path from 'node:path';
import {prepareFixturePanels,saveFixturePanels,readFixturePanels} from '../server/fixture-panels.mjs';
import {panelKey,fixtureSetPanels,defaultGrafanaPanels} from '../src/grafana-panels.mjs';

const configured=[{dashboardUid:'overview',panelId:9,title:'Latency'},{dashboardUid:'overview',panelId:10,title:'Requests'},{dashboardUid:'db',panelId:9,title:'DB latency'}];

test('a fixture set shows all Grafana panels unless some are chosen',()=>{
  assert.equal(prepareFixturePanels(undefined,configured),null);assert.equal(prepareFixturePanels(null,configured),null);
  assert.deepEqual(prepareFixturePanels(['overview:10','db:9','overview:10'],configured),['overview:10','db:9']);
  assert.deepEqual(prepareFixturePanels([],configured),[]);
  assert.deepEqual(fixtureSetPanels(configured,null),configured);
  assert.deepEqual(fixtureSetPanels(configured,['db:9','overview:9']).map(p=>p.title),['Latency','DB latency'],'Settings order is kept');
  assert.deepEqual(fixtureSetPanels(configured,['gone:1']),[],'a panel removed from Settings drops out');
  assert.equal(panelKey(configured[2]),'db:9');
  const builtIn=defaultGrafanaPanels();assert.equal(panelKey(builtIn[0]),'loadtest-unified-perf:4');assert.equal(new Set(builtIn.map(panelKey)).size,builtIn.length,'panels saved as a URL only still get distinct keys');
});

test('panel choices are validated against Settings and saved with the fixture set',()=>{
  for(const bad of ['overview:9',[9],Array.from({length:21},()=>'overview:9')])assert.throws(()=>prepareFixturePanels(bad,configured),e=>e.status===400);
  assert.throws(()=>prepareFixturePanels(['other:1'],configured),e=>e.status===400&&/no longer in Settings/.test(e.message));
  const set=path.join(mkdtempSync(path.join(tmpdir(),'fixture-panels-')),'set');
  assert.equal(readFixturePanels(set),null,'sets created before this choice show all panels');
  saveFixturePanels(set,['overview:10']);assert.deepEqual(readFixturePanels(set),['overview:10']);
  saveFixturePanels(set,null);assert.equal(readFixturePanels(set),null);
});
