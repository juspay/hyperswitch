<script>
import FlowRequests from './FlowRequests.svelte';
import {flowSteps,editedSteps,missingInputs} from './flow-requests.mjs';
// The requests each of the scenario's flows sends. Edits, and the values
// typed into them, are kept with the fixture set and sent by every run on it.
export let flows=[];export let disabled=false;
$: count=flows.reduce((sum,flow)=>sum+(flowSteps(flow.scenario)?.length||0),0);
$: edited=flows.reduce((sum,flow)=>sum+editedSteps(flow).length,0);
$: empty=flows.filter(flow=>Number(flow.weight)>0).reduce((sum,flow)=>sum+missingInputs(flow).length,0);
// Open when something must be filled in; stays as the user leaves it after that.
let open=null;$: if(open===null&&count)open=empty>0;
</script>
{#if count}
<details class="fixture-requests" bind:open><summary><h2>Requests</h2><span class:invalid={empty>0}>{empty?`${empty} required ${empty===1?'field':'fields'} empty`:`${count} requests${edited?` · ${edited} edited`:''}`}</span></summary>
<p>What each flow sends. Edits apply to every run that uses this fixture set.</p>
<FlowRequests bind:flows {disabled}/>
</details>
{/if}
<style>.fixture-requests{grid-column:1/-1;border-top:1px solid var(--border);padding-top:16px}.fixture-requests summary{display:flex;align-items:baseline;gap:10px;cursor:pointer}.fixture-requests summary h2{display:inline}.fixture-requests summary span{margin-left:auto;font-size:12px;color:var(--muted)}.fixture-requests summary span.invalid{color:var(--danger)}.fixture-requests>p{font-size:12px;color:var(--muted);margin:6px 0 0}</style>
