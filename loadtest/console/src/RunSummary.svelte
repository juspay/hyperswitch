<script>
import {environmentLabel} from './environments.mjs';
  import ScenarioChecks from './ScenarioChecks.svelte';
  import EvidenceRow from './EvidenceRow.svelte';
  import FlowBreakdown from './FlowBreakdown.svelte';
  import InfoTooltip from './InfoTooltip.svelte';
  import Icon from './Icon.svelte';
  import {resultCards, resultStatus} from './run-result-cards.mjs';
  import {timelineOverview, stageClock} from './scenario-overview.mjs';
  export let run;
  let openFlows=new Set();
  const toggleFlows=key=>{openFlows.has(key)?openFlows.delete(key):openFlows.add(key);openFlows=new Set(openFlows);};
  const number=(value,digits=2)=>value==null||!Number.isFinite(Number(value))?'—':Number(value).toLocaleString(undefined,{maximumFractionDigits:digits});
  const duration=value=>{
    if(value==null||!Number.isFinite(Number(value)))return '—';
    const total=Math.max(0,Math.round(Number(value))),hours=Math.floor(total/3600),minutes=Math.floor(total%3600/60),seconds=total%60;
    return [hours?`${hours}h`:'',minutes?`${minutes}m`:'',seconds||(!hours&&!minutes)?`${seconds}s`:''].filter(Boolean).join(' ');
  };
  const formatStartedAt=value=>{
    const date=new Date(value),day=date.getDate();
    const suffix=day%100>=11&&day%100<=13?'th':({1:'st',2:'nd',3:'rd'}[day%10]||'th');
    return `${day}${suffix} ${date.toLocaleString('en-GB',{month:'short'})}, ${date.getFullYear()} · ${date.toLocaleTimeString('en-US',{hour:'numeric',minute:'2-digit',second:'2-digit'})}`;
  };
  const labels={'HTTP errors (%)':'HTTP errors'};
  const units={'Successful TPS':' TPS','HTTP errors (%)':'%'};
  $: acceptance=run.acceptance;
  $: summary=run.scenarioChecks;
  $: cards=resultCards(summary);
  $: metrics=cards.flatMap(card=>card.metrics);
  $: failed=metrics.filter(metric=>metric.outcome==='fail').length;
  $: pending=run.live||!run.endedAt;
  $: verdict=pending?'In progress':summary?resultStatus(summary.verdict):!run.savedSettings?.limitsSaved?'Recorded':resultStatus(acceptance?.verdict);
  $: stages=(run.timeline||[]).map(stage=>{
    const dbStage=summary?.testCasePlan?.some(entry=>entry.id==='TC-04' && entry.groupIds.includes('fault-'+stage.index));
    return dbStage && stage.fault ? {...stage,fault:{...stage.fault,target:'DB'}} : stage;
  });
  $: steps=timelineOverview(stages).steps;
  $: throughput=summary?.steady?.checks.find(check=>check.id==='throughput')?.actual;
  $: httpErrors=summary?.steady?.checks.find(check=>check.id==='errors')?.actual;
  $: checks=(acceptance?.checks||[]).filter(check=>['Successful TPS','HTTP errors (%)'].includes(check.label)).map(check=>({...check,label:labels[check.label]||check.label,
    observed:number(check.actual)+(check.actual==null?'':units[check.label]||''),
    threshold:run.savedSettings?.limitsSaved?(check.label==='Successful TPS'?'≥ ':'≤ ')+number(check.limit)+(units[check.label]||''):'—',
    outcome:pending?'unmeasured':!run.savedSettings?.limitsSaved?'recorded':check.outcome}));
</script>

<section class="run-summary" aria-labelledby="run-summary-title">
  <div class="summary-head">
    <div><h2 id="run-summary-title">{run.profile?.name || 'Load test run'}</h2>
      <div class="summary-labels">
        {#if run.merchantCount}<span class="summary-label">{run.merchantCount===1?'Single merchant':run.merchantCount.toLocaleString()+' merchants'}</span>{/if}
        {#if run.environment}<span class="summary-label environment">{environmentLabel(run.environment)}</span>{/if}
        <span class="summary-label">{number(run.offeredTps)} TPS peak</span>
        <span class="summary-label">{duration(run.activeSeconds??run.elapsedSeconds)} active</span>
        <span class="summary-label">{duration(run.wallSeconds)} elapsed</span>
      </div>
    </div>
    <div class="summary-status"><span class="verdict" class:failed={verdict==='Failed'} class:passed={verdict==='Passed'}>
      {failed && verdict==='Failed' ? failed+' of '+metrics.length+' checks failed' : verdict}
    </span><small>{formatStartedAt(run.startedAt)}</small></div>
  </div>
  {#if steps.length}<ol class="stages" aria-label="Configured stages in active load time">
    {#each steps as step}<li class:fault={step.fault}><time>{stageClock(step.at)}</time><span>{step.label}</span></li>{/each}
  </ol>{/if}
</section>
{#if cards.length}<section class="case-grid" aria-label="Test case results">
  {#each cards as card,cardIndex}<article class="case-card">
    <div class="case-title"><h3>{card.title}{#if card.help}<InfoTooltip id={`card-help-${cardIndex}`} label={`About ${card.title}`} text={card.help}/>{/if}</h3><small>{card.passed} of {card.metrics.length} passed<InfoTooltip id={`card-count-${cardIndex}`} label="About this count" text="Headline metrics on this card that met their saved limit. A metric without a limit is recorded, not passed."/></small></div>
    <dl>{#each card.metrics as metric,metricIndex}<div><dt>{metric.label}{#if metric.help}<InfoTooltip id={`metric-help-${cardIndex}-${metricIndex}`} label={`About ${metric.label}`} text={metric.help}/>{/if}</dt>
      <dd class="case-value" class:breached={metric.outcome==='fail'}>{metric.value}</dd>
      {#if metric.note||metric.flows}<dd class="metric-foot">{#if metric.note}<span class="reference">{metric.note}</span>{/if}{#if metric.flows}<button type="button" class="flow-pill" aria-expanded={openFlows.has(`${cardIndex}-${metricIndex}`)} aria-controls={`metric-flows-${cardIndex}-${metricIndex}`} onclick={()=>toggleFlows(`${cardIndex}-${metricIndex}`)}><Icon name="chevron" size={12}/>By flow<span class="flow-count">{metric.flows.rows.length}</span></button>{/if}</dd>{/if}
      {#if metric.flows&&openFlows.has(`${cardIndex}-${metricIndex}`)}<dd><FlowBreakdown id={`metric-flows-${cardIndex}-${metricIndex}`} breakdown={metric.flows}/></dd>{/if}
    </div>{/each}</dl>
  </article>{/each}
</section>{/if}
<div class="evidence-heading"><h2>Run evidence</h2><slot name="recording"/></div>
<div class="evidence">
<EvidenceRow title="Load performance" first={throughput==null?'':number(throughput)+'% of target throughput'} second={httpErrors==null?'':number(httpErrors)+'% HTTP errors'}>
  {#if summary}<ScenarioChecks {summary} latencyPhases={run.serverLatencyPhases}/>{:else}
  <div class="table-wrap"><table><thead><tr><th>Metric</th><th class="numeric">Limit</th><th class="numeric">Observed</th><th>Verdict</th></tr></thead><tbody>
    {#each checks as check}<tr><td>{check.label}</td><td class="numeric muted">{check.threshold}</td><td class="numeric">{check.observed}</td><td><span class="check" class:failed={check.outcome==='fail'} class:passed={check.outcome==='pass'}>{check.outcome==='pass'?'Pass':check.outcome==='fail'?'Fail':'—'}</span></td></tr>{/each}
    <tr><td>Completed flows</td><td class="numeric muted">—</td><td class="numeric">{number(run.iterations,0)}</td><td class="muted">—</td></tr>
  </tbody></table></div>
  <h3 class="latency-title">Server-side latency</h3>
  <div class="table-wrap"><table class="latency-table"><thead><tr><th>State</th><th class="numeric">Samples</th><th class="numeric">p50 · ms</th><th class="numeric">p95 · ms</th><th class="numeric">p99 · ms</th></tr></thead><tbody>
    {#each run.serverLatencyPhases||[] as phase}<tr><td title={phase.state==='normal'?'Requests outside recorded outage and recovery windows':phase.state==='outage'?'Requests overlapping a vault outage or observed database unavailability':`Requests overlapping the first ${run.recoveryLatencySeconds||10} seconds after recovery, excluding outage requests`}>{phase.state==='normal'?'Normal':phase.state==='outage'?'Outage':`After recovery · first ${run.recoveryLatencySeconds||10}s`}</td><td class="numeric muted">{number(phase.count,0)}</td><td class="numeric">{number(phase.p50,1)}</td><td class="numeric">{number(phase.p95,1)}</td><td class="numeric">{number(phase.p99,1)}</td></tr>{:else}<tr><td colspan="5" class="muted">No successful latency samples recorded</td></tr>{/each}
  </tbody></table></div>
  {/if}
</EvidenceRow>
<slot/>
</div>

<style>
.run-summary,.case-card,.evidence{background:var(--surface);border:1px solid var(--border);border-radius:var(--radius)}
.run-summary{padding:20px}.summary-head,.case-title,.evidence-heading{display:flex;align-items:baseline;justify-content:space-between;gap:12px;flex-wrap:wrap}
.summary-head h2{font-size:20px}.summary-labels{display:flex;gap:6px;flex-wrap:wrap;margin-top:8px}
.summary-label,.verdict{padding:3px 7px;border-radius:4px;background:var(--surface-muted);font-size:12px;color:var(--muted)}
.environment{background:var(--accent-soft);color:var(--accent)}.verdict.failed{background:var(--danger-soft);color:var(--danger)}.verdict.passed{color:var(--success)}
.summary-status{display:grid;justify-items:end;gap:5px}small,.reference{font-size:12px;color:var(--muted)}
.stages{display:flex;list-style:none;margin:16px 0 0;padding:0;max-width:660px;overflow:auto}
.stages li{position:relative;flex:1 0 96px;padding-right:10px;font-size:13px}
.stages li:last-child{flex:0 0 auto}.stages time{display:block;color:var(--muted);font-size:12px;font-variant-numeric:tabular-nums}
.stages time::before{content:'';display:block;width:7px;height:7px;border-radius:50%;background:var(--subtle);margin-bottom:5px}
.stages li:not(:last-child)::after{content:'';position:absolute;top:3px;left:7px;right:0;border-top:1px solid var(--border)}.stages .fault time::before{background:var(--warning)}
.case-grid{display:grid;grid-template-columns:repeat(auto-fit,minmax(min(100%,340px),1fr));gap:12px;margin-top:12px}
.case-card{padding:16px 18px;min-width:0}.case-title h3,.evidence-heading h2{font-size:15px}.case-card dl{display:grid;grid-template-columns:repeat(auto-fit,minmax(min(100%,140px),1fr));gap:14px;margin:16px 0 0}
.case-card .metric-foot{display:flex;align-items:center;flex-wrap:wrap;gap:4px 10px;margin-top:2px}.case-card .metric-foot .flow-pill{margin-left:0}
.case-card dt{font-size:13px;color:var(--muted);font-weight:550}.case-card dd{margin:0}.case-card .case-value{font-size:27px;line-height:1.3;font-weight:650;letter-spacing:-.04em;color:var(--ink);font-variant-numeric:tabular-nums}.case-card .case-value.breached{color:var(--danger)}
.evidence-heading{margin:22px 0 8px}.evidence{overflow:clip;min-width:0}
/* Evidence column headers read as labels, not data: small capitals over a stronger rule, no fill. */
/* Evidence rows are read, not clicked: no hover highlight anywhere under Run evidence. */
.evidence :global(tbody tr:hover){background:none}
/* A soft fill marks the header row. */
/* One header style and one left edge (8px) for every evidence table, so they line up down the page. */
.evidence :global(thead th),.evidence :global(.column-head){padding-top:9px;padding-bottom:9px;background:var(--surface-muted);font-size:10.5px;font-weight:600;letter-spacing:.05em;text-transform:uppercase;color:var(--muted);border-bottom:1px solid var(--border-strong)}.latency-title{margin:18px 0 8px}
.numeric{text-align:right;font-variant-numeric:tabular-nums;white-space:nowrap}.muted{color:var(--muted)}.check{font-size:11px;color:var(--muted)}.check.failed{color:var(--danger);font-weight:500}.check.passed{color:var(--success)}.table-wrap{border-top:1px solid var(--border)}td,th{padding-top:10px;padding-bottom:10px}td:last-child,th:last-child{width:90px;padding-left:24px}@media(max-width:600px){.run-summary{padding:16px}.summary-status{justify-items:start}table{min-width:460px}}
</style>
