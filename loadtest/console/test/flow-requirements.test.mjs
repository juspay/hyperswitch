import test from 'node:test';
import assert from 'node:assert/strict';
import {flowInputNote,flowsNeedingInputs,missingRequiredConnectors,flowSearchText} from '../src/flow-requirements.mjs';
import {flowCatalog,flowAvailable} from '../src/flow-catalog.mjs';
import {flows} from '../server/state.mjs';

test('network-token flows are selectable and accepted by the server', () => {
  for (const type of ['nt_mit_ntid','nt_cit_cryptogram']) {
    assert.ok(flowCatalog.some(([key]) => key === type));
    assert.ok(flowAvailable(type));
    assert.ok(flows.includes(type));
  }
});

test('notes say network token details are entered during fixture creation', () => {
  assert.equal(flowInputNote('nt_mit_ntid'), 'Needs network token details, entered during fixture creation.');
  assert.equal(flowInputNote('nt_cit_cryptogram'), 'Needs network token details, entered during fixture creation.');
  assert.equal(flowInputNote('guest'), '');
});

test('only weighted input flows count, and they need Worldpay RAFT as a real connector', () => {
  const mix = [{scenario:'guest',weight:50},{scenario:'nt_mit_ntid',weight:50},{scenario:'nt_cit_cryptogram',weight:0}];
  assert.deepEqual(flowsNeedingInputs(mix), ['nt_mit_ntid']);
  assert.deepEqual(missingRequiredConnectors(mix, {mode:'dummy',mix:[{connector:'stripe_test',weight:100}]}), ['worldpayraft']);
  assert.deepEqual(missingRequiredConnectors(mix, {mode:'real',mix:[{connector:'worldpayraft',weight:100}]}), []);
  assert.deepEqual(missingRequiredConnectors([{scenario:'guest',weight:100}], {mode:'dummy',mix:[]}), []);
});

test('picker search finds network-token flows by connector and abbreviation', () => {
  for (const query of ['worldpay','raft','nt']) {
    assert.ok(flowSearchText('nt_mit_ntid', 'Network token · MIT (NTID)').includes(query));
    assert.ok(flowSearchText('nt_cit_cryptogram', 'Network token · CIT (cryptogram)').includes(query));
  }
  assert.ok(!flowSearchText('guest', 'Guest payment').includes('raft'));
});
