<script>
  import EvidenceRow from './EvidenceRow.svelte';
  import Icon from './Icon.svelte';
  import InfoTooltip from './InfoTooltip.svelte';
  import {latencyPathHelp} from './metric-help.mjs';
  export let result;
  /** @type {{scope?:string,successful:number,outageAttempts:number,outageFailures:number}|null} */
  export let completion=null;
  const number=value=>value==null?'—':Number(value).toLocaleString(undefined,{maximumFractionDigits:1});
  const statistics=['min','max','mean','median','p99'];
  // HS overhead: Hyperswitch's own processing time (x-hs-latency), excluding the connector call.
  const latencyPaths=[['hs','HS overhead'],['full','Full confirm']];
  $: rows=[...(result?.rows||[]),...(result?.inconclusive?[result.inconclusive]:[])];
  $: latencyRows=rows.filter(row=>row.connector!==null||row.latency?.hs?.count||row.latency?.full?.count);
  $: attributed=rows.filter(row=>row.connector!==null).reduce((sum,row)=>sum+row.confirmations,0);
  $: totalSucceeded=rows.reduce((sum,row)=>sum+row.successes,0);
  $: outageSucceeded=completion?completion.outageAttempts-completion.outageFailures:0;
  // Expanded per-flow rows, keyed by table and connector.
  let openFlows=new Set();
  const toggleFlows=key=>{if(openFlows.has(key))openFlows.delete(key);else openFlows.add(key);openFlows=openFlows;};
  const hasFlows=row=>row.flows?.length>1;
  $: reconciled=completion?.scope==='payment_confirm_outside_outage'&&completion.successful+outageSucceeded===totalSucceeded;
</script>
{#if rows.length}
  <EvidenceRow title="Connector responses" first={number(attributed)+' attributed'} second={result.inconclusive?number(result.inconclusive.confirmations)+' inconclusive':''}>
    <div class="table-wrap"><table aria-label="Connector responses across the full run">
      <thead><tr><th>Connector</th><th>Flows sent</th><th title="Routed share among confirmations that reported a connector">Target / routed</th><th>Confirmations</th><th>Succeeded</th><th>Failed</th></tr></thead>
      <tbody>{#each rows as row (row.connector)}
        {@const key=`responses:${row.connector}`}
        <tr><th scope="row" class:inconclusive={row.connector===null}>{row.connector??'Inconclusive'}{#if hasFlows(row)}<button type="button" class="flow-pill" aria-expanded={openFlows.has(key)} onclick={()=>toggleFlows(key)}><Icon name="chevron" size={12}/>By flow</button>{/if}</th><td>{number(row.assigned)}</td><td>{row.connector?`${number(row.targetPercent)}% / ${number(row.observedPercent)}%`:'—'}</td><td>{number(row.confirmations)}</td><td>{number(row.successes)}</td><td>{number(row.failures)}</td></tr>
        {#if hasFlows(row)&&openFlows.has(key)}{#each row.flows as flow (flow.name)}<tr class="flow-row"><th scope="row">{flow.label}</th><td>{number(flow.assigned)}</td><td>—</td><td>{number(flow.confirmations)}</td><td>{number(flow.successes)}</td><td class:failed={flow.failures>0}>{number(flow.failures)}</td></tr>{/each}{/if}
      {/each}</tbody>
    </table></div>
    {#if completion&&reconciled&&completion.outageAttempts}<p>{number(completion.successful)} succeeded outside outage · {number(outageSucceeded)} overlapping outage.</p>{/if}
    {#if result.inconclusive}<p>Inconclusive: connector not reported.{#if result.inconclusive.http5xx}{' '}{number(result.inconclusive.http5xx)} HTTP 5xx {result.inconclusive.http5xx===1?'response':'responses'}.{/if}{' '}Confirmation outcomes remain counted.</p>{/if}
    <div class="latency-heading"><h3>Steady-load latency <span>· ms</span></h3><p>Successful confirmations before faults and after recovery settling.</p></div>
    {#if result.latencyScope==='settled_steady_load'}
      <div class="table-wrap"><table class="latency-statistics" aria-label="Steady-load connector latency"><thead><tr><th>Connector</th><th>Latency</th><th>Samples</th><th>Min</th><th>Max</th><th>Mean</th><th>Median</th><th>p99</th></tr></thead><tbody>
        {#each latencyRows as row (row.connector)}
          {@const flowKey=`latency:${row.connector}`}
          {#each latencyPaths as [key,label],index}
            <tr>{#if index===0}<th scope="row" rowspan="2">{row.connector??'Inconclusive'}{#if hasFlows(row)}<button type="button" class="flow-pill" aria-expanded={openFlows.has(flowKey)} onclick={()=>toggleFlows(flowKey)}><Icon name="chevron" size={12}/>By flow</button>{/if}</th>{/if}<td class="path">{label}<InfoTooltip id={`latency-path-${row.connector}-${key}`} label={`About ${label}`} text={latencyPathHelp[key]}/></td><td>{number(row.latency[key].count)}</td>{#each statistics as stat}<td class:p99={stat==='p99'}>{number(row.latency[key][stat])}</td>{/each}</tr>
          {/each}
          {#if hasFlows(row)&&openFlows.has(flowKey)}{#each row.flows as flow (flow.name)}{#each latencyPaths as [key,label],index}
            <tr class="flow-row">{#if index===0}<th scope="row" rowspan="2">{flow.label}</th>{/if}<td class="path">{label}</td><td>{number(flow.latency[key].count)}</td>{#each statistics as stat}<td class:p99={stat==='p99'}>{number(flow.latency[key][stat])}</td>{/each}</tr>
          {/each}{/each}{/if}
        {/each}
      </tbody></table></div>
    {:else}<p>Steady-load latency is unavailable for this recording.</p>{/if}
  </EvidenceRow>
{/if}

<style>
  table{font-variant-numeric:tabular-nums}
  /* Row headers are labels, not column headers: no header shading. */
  tbody th{background:none;font-weight:500;color:var(--ink)}
  /* Match the cells: no closing line under the last row label, including a two-row label. */
  tbody tr:last-child th,tbody tr:nth-last-child(2) th[rowspan]{border-bottom:0}
  .flow-row th,.flow-row td{background:var(--surface-muted);color:var(--muted);font-weight:400;padding-top:7px;padding-bottom:7px}
  .flow-row th{padding-left:22px}
  /* Same 8px edge as the other evidence tables. */
  th:first-child,td:first-child{padding-left:8px}th:last-child,td:last-child{padding-right:8px}
  /* Text until opened, matching the evidence tables. */
  .flow-pill{border-color:transparent}.flow-pill:hover{border-color:transparent}.flow-pill[aria-expanded="true"]{border-color:var(--accent)}
  /* Evidence rows are not clickable, and a connector's rows share a spanning cell, so a row hover lights up only part of it. */
  tbody tr:hover{background:none}
  .flow-row td.failed{color:var(--danger)}th,td{text-align:right;white-space:nowrap}th:first-child,.path{text-align:left}
  .latency-statistics th[rowspan]{vertical-align:middle}.latency-statistics{min-width:600px}
  p{margin:10px 8px 0;font-size:12px;color:var(--muted)}.inconclusive{color:var(--muted)}.p99{font-weight:550}
  .latency-heading{margin-top:18px;padding:14px 8px 0;border-top:1px solid var(--border)}.latency-heading h3{font-size:13px;margin:0}.latency-heading h3 span{color:var(--muted);font-weight:400}.latency-heading p{margin:5px 0 10px;font-size:11px}
</style>
