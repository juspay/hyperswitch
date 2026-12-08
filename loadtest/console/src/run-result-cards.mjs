import {formatTestCaseLimit, formatTestCaseValue, resultTestCases} from './result-test-cases.mjs';
import {flowBreakdown} from './flow-breakdown.mjs';
import {familyHelp, metricHelp, testCaseHelp} from './metric-help.mjs';

const statusLabels = {
  pass: 'Passed', fail: 'Failed', recorded: 'Recorded', not_run: 'Not run',
  unmeasured: 'Unmeasured', not_measured: 'Not measured', incomplete: 'Incomplete', in_progress: 'In progress'
};

export const resultStatus = outcome => statusLabels[outcome] ?? 'Recorded';

function headline(testCase, completion, settlingSeconds) {
  const {id, outcome, checks} = testCase;
  const preferred = {'TC-02':'p99', 'TC-04':'recovery', 'TC-05':'application-reconnection',
    'TC-06':'recovery', 'TC-10':'recovery', completion:'completion'}[id];
  // Surface the check that explains the verdict, including integrity and recovery failures.
  const matching = checks.filter(check => check.outcome === outcome);
  const check = matching.find(check => check.id === preferred) ?? matching[0];
  const help = metricHelp(check, {settlingSeconds}) ?? testCaseHelp[id] ?? null;
  if (!check || check.actual == null || outcome === 'not_run') {
    return {id:check?.id ?? id, label:testCase.title, value:resultStatus(outcome), note:check?.label ?? testCase.expected, outcome,
      help:testCaseHelp[id] ?? null, flows:null};
  }
  if (id === 'completion') {
    const scope = completion.scope ? 'outside outage' : 'flows';
    return {id:check.id, label:completion.scope ? 'Confirmation success' : 'Flow completion',
      value:formatTestCaseValue(check), note:`${completion.successful.toLocaleString()} / ${completion.expected.toLocaleString()} ${scope}`, outcome,
      help, flows:flowBreakdown(check, 'Confirmation success')};
  }
  if (id === 'TC-05') {
    // Payments started while the database was out: how many still succeeded, across every failover.
    // Succeeded plus failed equals the number started.
    const outages = checks.filter(row => row.id === check.id && row.outage).map(row => row.outage);
    const [succeeded, finished] = outages.reduce(([s, f], row) => [s + row.parts[0], f + row.parts[1]], [0, 0]);
    if (!finished) {
      // Runs recorded before the totals were kept only have the count.
      return {id:check.id, label:'Payment traffic after recovery', value:outcome === 'pass' ? formatTestCaseValue(check) : resultStatus(outcome),
        note:testCase.observed, outcome, help, flows:flowBreakdown(check, 'Confirmations after recovery')};
    }
    const share = parts => parts?.[1] > 0 ? 100 * parts[0] / parts[1] : null;
    const flowParts = new Map();
    for (const row of outages) for (const flow of row.byFlow ?? []) {
      const sum = flowParts.get(flow.name) ?? {name:flow.name, label:flow.label, parts:[0, 0]};
      sum.parts = [sum.parts[0] + (flow.parts?.[0] ?? 0), sum.parts[1] + (flow.parts?.[1] ?? 0)];
      flowParts.set(flow.name, sum);
    }
    const percent = {...check, actual:share([succeeded, finished]), unit:'%', limit:null,
      byFlow:flowParts.size ? [...flowParts.values()].map(flow => ({...flow, actual:share(flow.parts), samples:null})) : undefined};
    const failed = finished - succeeded;
    return {id:check.id, label:'Outage payments recovered', value:formatTestCaseValue(percent),
      note:`${succeeded.toLocaleString()} of ${finished.toLocaleString()} payments started during the outage succeeded · ${failed.toLocaleString()} failed`, outcome, help,
      flows:flowBreakdown(percent, 'Outage payments recovered')};
  }
  const label = check.id === 'p99' ? 'Server-side p99' : check.id === 'recovery' ? 'Recovery time' : check.label;
  const note = check.limit == null ? check.sourceLabel : `Limit ${formatTestCaseLimit(check)}`;
  // Recovery time is one infrastructure fact; the flow view shows each flow's
  // outage impact instead, as a rate so flows with more traffic don't dominate.
  const flows = check.id === 'recovery'
    ? flowBreakdown(checks.find(row => row.id === 'errors' && String(row.source).startsWith('fault-')), 'HTTP errors during the outage')
    : flowBreakdown(check, label);
  return {id:check.id, label, value:formatTestCaseValue(check), note, outcome, help, flows};
}

export function resultCards(summary) {
  if (!summary) return [];
  const cases = resultTestCases(summary).flatMap(section => section.cases);
  const cards = [];
  const families = {
    'Steady-load performance': ['TC-02', 'completion'],
    'Database failover': ['TC-04', 'TC-05'],
    'Cache failover': ['TC-06'],
    'Card vault interruption': ['TC-10']
  };
  for (const [title, ids] of Object.entries(families)) {
    const present = ids.flatMap(id => cases.filter(row => row.id === id));
    if (!present.length) continue;
    const metrics = present.map(row => headline(row, summary.completion, summary.latencySettlingSeconds));
    const cardTitle = present.length === 1 && present[0].id === 'completion' ? present[0].title : title;
    cards.push({title:cardTitle, help:familyHelp[cardTitle] ?? null,
      metrics, passed:metrics.filter(metric => metric.outcome === 'pass').length});
  }
  return cards;
}
