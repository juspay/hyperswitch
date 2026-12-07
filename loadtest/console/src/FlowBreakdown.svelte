<script>
  import {minimumTailSamples} from './flow-breakdown.mjs';
  // Per-flow values for one card metric. The toggle lives beside the metric's note.
  export let breakdown;
  export let id;
</script>

{#if breakdown}
  <table {id} class="flow-breakdown" aria-label={`${breakdown.title} by flow`}>
    <tbody>
      {#each breakdown.rows as row (row.name)}
        <tr class:breach={row.breach}>
          <th scope="row">{row.label}</th>
          <td>
            <span class="value" class:low={row.lowSample} title={row.lowSample?`Fewer than ${minimumTailSamples} samples: this percentile is close to the maximum`:undefined}>{row.value}</span>
            {#if row.detail}<small title={row.detailHelp}>{row.detail}</small>{/if}
          </td>
        </tr>
      {/each}
    </tbody>
  </table>
{/if}

<style>
  table{width:100%;max-width:320px;margin-top:10px;border-collapse:collapse;table-layout:auto}
  th,td{padding:6px 0;font-size:12px;vertical-align:top;border:0;border-top:1px solid var(--border);background:none}
  tr:first-child th,tr:first-child td{border-top:0}
  /* Plain evidence rows: nothing to click, so no hover highlight. */
  tr:hover{background:none}
  th{padding-right:12px;text-align:left;font-weight:400;color:var(--muted);white-space:normal}
  td{text-align:right}
  .value{display:block;font-weight:600;color:var(--ink);font-variant-numeric:tabular-nums;white-space:nowrap}
  small{display:block;margin-top:1px;color:var(--muted);font-size:11px;font-variant-numeric:tabular-nums;white-space:nowrap}
  .breach .value,.breach th{color:var(--danger)}
  .low{color:var(--muted);font-weight:500}
</style>
