<script>
  import {resultTestCases,formatTestCaseValue,formatTestCaseLimit} from './result-test-cases.mjs';
  import {flowBreakdown,minimumTailSamples} from './flow-breakdown.mjs';
  import {metricHelp,testCaseHelp,periodHelp,latencyStateHelp} from './metric-help.mjs';
  import InfoTooltip from './InfoTooltip.svelte';
  import Icon from './Icon.svelte';
  export let summary;
  export let latencyPhases=null;
  $: sections=resultTestCases(summary);
  $: states=(summary.states??latencyPhases??[]).filter(s=>s.count>0||s.windowExpected);
  const latencyCheck=check=>/^p(50|95|99)$/.test(check.id);
  const periodMetrics=new Set(['tps','errors','failed','completed']);
  const periods=testCase=>(summary.groups||[]).filter(g=>['fault','recovery'].includes(g.kind)&&testCase.checks.some(c=>c.source===g.id));
  const metric=(group,id)=>group.checks.find(c=>c.id===id);
  const p99Limit=state=>state==='normal'?metric(summary.steady||{checks:[]},'p99')?.limit:state==='recovery'?(summary.groups||[]).filter(g=>g.kind==='recovery').flatMap(g=>g.checks).find(c=>c.id==='p99'&&c.limit!=null)?.limit:null;
  const detailChecks=testCase=>testCase.checks.filter(c=>!latencyCheck(c)&&!(periods(testCase).length&&periodMetrics.has(c.id)));
  const number=(value,digits=1)=>value==null||!Number.isFinite(value)?'—':value.toLocaleString(undefined,{maximumFractionDigits:digits});
  const verdictLabel=check=>check.outcome==='not_measured'&&(check.id==='lost'||check.checks?.some(c=>c.id==='lost'&&c.outcome==='not_measured'))?'Reconciliation required':labels[check.outcome];
  $: settling=summary.latencySettlingSeconds;
  // Expanded per-flow rows, keyed by test case and check position.
  let openFlows=new Set();
  const toggleFlows=key=>{if(openFlows.has(key))openFlows.delete(key);else openFlows.add(key);openFlows=openFlows;};
  const stateLabel=state=>state==='normal'?'Steady load':state==='outage'?'Outage':'After recovery';
  const labels={pass:'Pass',fail:'Fail',recorded:'—',not_measured:'Pending verification',not_run:'Not run',in_progress:'In progress',incomplete:'Incomplete'};
</script>

{#snippet caseRow(testCase)}
  <span class="case-name">{testCase.title}{#if testCaseHelp[testCase.id]}<InfoTooltip id={`case-help-${testCase.id}`} label={`About ${testCase.title}`} text={testCaseHelp[testCase.id]}/>{/if}</span><span class="muted">{testCase.expected}</span><span>{testCase.observed}{#if testCase.failureReason}<small class="failed">{testCase.failureReason}</small>{/if}</span><span class="outcome" class:passed={testCase.outcome==='pass'} class:failed={testCase.outcome==='fail'}>{verdictLabel(testCase)}</span>
{/snippet}

<div class="case-table">
  <div class="case-row column-head" aria-hidden="true"><span>Test case</span><span>Expected</span><span>Observed</span><span>Verdict</span></div>
  {#each sections as section (section.id)}
    <section aria-labelledby={`case-section-${section.id}`}>
      <h3 id={`case-section-${section.id}`}>{section.title}</h3>
      {#each section.cases as testCase (testCase.id)}
        {#if detailChecks(testCase).length>1||periods(testCase).length||testCase.checks.some(c=>c.byFlow?.length>1)}
        <details class="test-case">
          <summary class="case-row">{@render caseRow(testCase)}</summary>
          <div class="detail-table"><table class="case-detail"><thead><tr><th>Check</th><th class="numeric">Limit</th><th class="numeric">Observed</th><th>Verdict</th></tr></thead><tbody>
            {#each detailChecks(testCase) as check,index (`${check.source||''}:${check.id}:${index}`)}
              {@const key=`${testCase.id}:${check.source||''}:${check.id}:${index}`}
              {@const breakdown=flowBreakdown(check)}
              {@const help=metricHelp(check,{settlingSeconds:settling})}
              <tr><td><div class="row-label"><span>{check.label}{#if help}<InfoTooltip id={`check-help-${testCase.id}-${index}`} label={`About ${check.label}`} text={help}/>{/if}</span>{#if breakdown}<button type="button" class="flow-pill" aria-expanded={openFlows.has(key)} onclick={()=>toggleFlows(key)}><Icon name="chevron" size={12}/>By flow</button>{/if}</div></td><td class="numeric muted">{formatTestCaseLimit(check)}</td><td class="numeric">{formatTestCaseValue(check)}</td><td><span class="outcome" class:passed={check.outcome==='pass'} class:failed={check.outcome==='fail'}>{verdictLabel(check)}</span></td></tr>
              {#if breakdown&&openFlows.has(key)}{#each breakdown.rows as flow (flow.name)}<tr class="flow-row" class:breach={flow.breach}><td>{flow.label}</td><td class="numeric muted"></td><td class="numeric" class:low={flow.lowSample}>{flow.value}{#if flow.detail}<small>{flow.detail}</small>{/if}</td><td></td></tr>{/each}{/if}
            {:else}<tr><td colspan="4" class="muted">No execution evidence recorded for this test case.</td></tr>{/each}
          </tbody></table></div>
          {#if periods(testCase).length}
            <div class="detail-table"><table class="case-detail" aria-label="Outage and recovery measurements"><thead><tr><th>Period</th><th class="numeric">Successful TPS</th><th class="numeric">HTTP errors</th><th class="numeric">Completed flows</th></tr></thead><tbody>
              {#each periods(testCase) as period,periodIndex}<tr><td>{period.kind==='fault'?'Outage':'After recovery'}<InfoTooltip id={`period-help-${testCase.id}-${periodIndex}`} label="About this period" text={period.kind==='fault'?periodHelp.fault:periodHelp.recovery(settling)}/></td><td class="numeric">{number(metric(period,'tps')?.actual)}</td><td class="numeric">{number(metric(period,'errors')?.actual)}%</td><td class="numeric">{number(metric(period,'completed')?.actual,0)}</td></tr>{/each}
            </tbody></table></div>
          {/if}
        </details>
        {:else}
          <div class="test-case case-row">{@render caseRow(testCase)}</div>
        {/if}
      {/each}
    </section>
  {/each}
</div>
{#if states.length}
  <h3 class="latency-title">Server-side latency</h3>
  {#if summary.latencySettlingSeconds!=null}<p class="latency-note">Successful payment confirmations in settled periods · {summary.latencySettlingSeconds}s transition settling · restoration and cross-state flows excluded</p>{/if}
  <div class="detail-table latency"><table><thead><tr><th>State</th><th class="numeric">p50 · ms</th><th class="numeric">p95 · ms</th><th class="numeric">p99 · ms</th></tr></thead><tbody>
    {#each states as state}<tr><td><div class="row-label"><span>{stateLabel(state.state)}<InfoTooltip id={`state-help-${state.state}`} label={`About ${stateLabel(state.state)}`} text={latencyStateHelp[state.state]?.(settling)??''}/></span>{#if state.flows?.length>1&&state.count>0}<button type="button" class="flow-pill" aria-expanded={openFlows.has(`state:${state.state}`)} onclick={()=>toggleFlows(`state:${state.state}`)}><Icon name="chevron" size={12}/>By flow</button>{/if}</div></td><td class="numeric">{number(state.p50)}</td><td class="numeric">{number(state.p95)}</td><td class="numeric" class:failed={p99Limit(state.state)!=null&&state.p99>p99Limit(state.state)}>{number(state.p99)}{#if p99Limit(state.state)!=null&&state.p99>p99Limit(state.state)}<small>Limit ≤ {number(p99Limit(state.state))} ms</small>{/if}</td></tr>
      {#if state.flows?.length>1&&state.count>0&&openFlows.has(`state:${state.state}`)}{#each state.flows as flow (flow.name)}<tr class="flow-row"><td>{flow.label}<small title="Sample size: successful payments whose latency was measured">{number(flow.count,0)} {flow.count===1?'payment':'payments'}</small></td><td class="numeric">{number(flow.p50)}</td><td class="numeric" class:low={flow.count<minimumTailSamples}>{number(flow.p95)}</td><td class="numeric" class:low={flow.count<minimumTailSamples} class:failed={p99Limit(state.state)!=null&&flow.p99>p99Limit(state.state)}>{number(flow.p99)}</td></tr>{/each}{/if}
    {/each}
  </tbody></table></div>
{/if}

<style>
  /* Test cases share one four-column grid; nested tables reuse it so values sit under their headers. */
  .case-table{min-width:0}
  /* The same four percentage columns as .case-detail below, so nested headers and values line up exactly. */
  .case-row{display:grid;grid-template-columns:29.5% 23.5% 32.5% 14.5%;gap:0;align-items:start;min-width:0;font-size:12px;padding:12px 8px}
  .case-row>span{min-width:0;overflow-wrap:anywhere;padding-right:16px}.case-row>span:last-child{padding-right:0}
  .column-head{padding-top:9px;padding-bottom:9px;border-bottom:1px solid var(--border);color:var(--muted);font-size:11px;font-weight:500}
  .case-table h3{margin:0;padding:16px 8px 6px;font-size:12px;font-weight:600}
  .test-case{border-bottom:1px solid var(--border)}
  section:last-child>.test-case:last-child{border-bottom:0}
  summary{cursor:pointer;list-style:none;font-weight:400;line-height:1.45}summary::-webkit-details-marker{display:none}summary::before{display:none;content:none}
  /* The arrow is a flex item, so it stays centred on the title whatever the line height (the help icon makes the line taller). */
  .case-name{display:flex;align-items:center;color:var(--ink)}
  .case-name::before{content:'';flex:none;width:10px;height:10px;margin:0 6px 0 0}
  summary .case-name::before{background:currentColor;-webkit-mask:var(--chevron) center/contain no-repeat;mask:var(--chevron) center/contain no-repeat;transition:transform .16s}
  .test-case[open] summary .case-name::before{transform:rotate(90deg)}
  .test-case[open] summary .case-name{font-weight:550}
  summary.case-row{border-radius:6px}summary.case-row:hover{background:var(--hover-bg)}
  .detail-table{min-width:0}
  .test-case .detail-table{padding:0 8px 14px}
  .test-case .detail-table+.detail-table{padding-top:4px}
  table{width:100%;table-layout:fixed}
  th,td{padding:9px 12px;font-size:12px;overflow-wrap:anywhere;background:none}
  thead th{padding-top:7px;padding-bottom:7px;color:var(--muted);font-size:11px;font-weight:500;background:none}
  tbody tr:hover{background:none}
  th:first-child,td:first-child{padding-left:0;width:44%}
  th:last-child,td:last-child{padding-right:0;padding-left:16px;width:22%}
  .case-detail th,.case-detail td{padding-left:0;padding-right:16px;text-align:left}
  /* The table is inset 8px to share the test case columns; its header fill and rule reach out to the row edges. */
  .case-detail thead th:first-child{box-shadow:-8px 0 0 var(--surface-muted),-8px 1px 0 var(--border-strong)}
  .case-detail thead th:last-child{box-shadow:8px 0 0 var(--surface-muted),8px 1px 0 var(--border-strong)}
  .case-detail th:nth-child(1),.case-detail td:nth-child(1){width:29.5%}
  .case-detail th:nth-child(2),.case-detail td:nth-child(2){width:23.5%}
  .case-detail th:nth-child(3),.case-detail td:nth-child(3){width:32.5%}
  .case-detail th:nth-child(4),.case-detail td:nth-child(4){width:14.5%;padding-right:0}
  .case-detail .numeric{text-align:left}
  .latency-title{margin:22px 8px 4px;font-size:12px;font-weight:600}
  .latency-note{margin:0 8px 6px;color:var(--muted);font-size:11px}
  /* Tables outside a test case sit on the same 8px edge as the test case rows. */
  table:not(.case-detail) th:first-child,table:not(.case-detail) td:first-child{padding-left:8px}
  table:not(.case-detail) th:last-child,table:not(.case-detail) td:last-child{padding-right:8px}
  .numeric{text-align:right;white-space:nowrap;font-variant-numeric:tabular-nums}
  .muted,.outcome{color:var(--muted)}.outcome{font-size:11px;white-space:normal;overflow-wrap:anywhere}
  .passed{color:var(--success)}.failed{color:var(--danger);font-weight:500}
  small{display:block;color:var(--muted);font-size:10px;margin-top:3px}
  /* In tables the toggle is text until opened, so a column of them does not read as a column of buttons. */
  .row-label{display:flex;align-items:center;justify-content:space-between;gap:8px}.row-label>span{min-width:0}
  .flow-pill{flex-shrink:0;margin-left:0;border-color:transparent}
  .flow-pill:hover{border-color:transparent}
  .flow-pill[aria-expanded="true"]{border-color:var(--accent)}
  .flow-row td{padding-top:6px;padding-bottom:6px;color:var(--muted);background:var(--surface-muted)}
  .flow-row td:first-child{padding-left:14px}
  .flow-row.breach td{color:var(--danger);font-weight:600}
  .flow-row .low{color:var(--subtle,var(--muted))}
  .flow-row td.failed{color:var(--danger);font-weight:500}
  @media(max-width:600px){.case-row{grid-template-columns:minmax(0,1fr) minmax(0,1fr);gap:8px}.column-head{display:none}.case-name{grid-column:1/-1}.numeric{white-space:normal}th,td{padding:8px 4px}th:first-child,td:first-child{width:38%}th:last-child,td:last-child{padding-left:6px}
    .case-detail th:nth-child(n),.case-detail td:nth-child(n){width:auto;padding-right:8px}.case-detail th:nth-child(1),.case-detail td:nth-child(1){width:38%}}
</style>
