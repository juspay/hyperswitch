<script>
import Icon from './Icon.svelte';
import ConnectionStatus from './ConnectionStatus.svelte';
import FollowingLog from './FollowingLog.svelte';
import {fixtureSteps} from './fixture-steps.mjs';
import {onMount} from 'svelte';
// Progress of a fixture setup job: status, one line of steps, and the events
// and provisioning output folded into Details.
export let job;export let active=false;export let merchantCount=0;export let connection='connecting';export let updatedAt=0;export let onstop=()=>{};
$: steps=fixtureSteps(job);
$: done=job.progress?.fixtures?.completed ?? 0;
$: total=job.progress?.fixtures?.total ?? merchantCount;
// The service refresh wait counts down every second between progress updates.
let now=Date.now(),anchor={value:null,at:0};
$: refresh=steps.find(step=>step.label==='Service refresh');
$: if((refresh?.remaining??null)!==anchor.value)anchor={value:refresh?.remaining??null,at:Date.now()};
$: countdown=anchor.value==null?null:Math.max(0,Math.ceil(anchor.value-(now-anchor.at)/1000));
onMount(()=>{const timer=setInterval(()=>now=Date.now(),1000);return()=>clearInterval(timer);});
const detail=(step,_tick)=>step===refresh&&step.status==='running'&&countdown!=null?`${countdown}s remaining`:step.detail;
const statusLabel=status=>status.charAt(0).toUpperCase()+status.slice(1);
</script>
<section class="activity setup-panel" aria-label="Fixture setup">
<div class="setup-head"><h2>Fixture setup</h2><span class="setup-status" class:done={job.status==='complete'} class:bad={['failed','cancelled','interrupted'].includes(job.status)}>{statusLabel(job.status)}</span>{#if active}<ConnectionStatus state={connection} {updatedAt}/><button class="secondary danger" onclick={onstop}>Stop</button>{/if}</div>
{#if active}<progress aria-label="Fixture provisioning progress" value={done} max={total}></progress>{/if}
<ul class="setup-steps" aria-label="Fixture setup steps">{#each steps as step}<li class={step.status}><span class="mark" aria-hidden="true">{#if step.status==='complete'}<Icon name="check"/>{/if}</span><span>{step.label==='Merchants'?`Merchants · ${done}/${total}`:step.label}</span><span class="sr-only">{step.status}</span>{#if step.status!=='complete'&&step.label!=='Merchants'&&detail(step,countdown)}<small>{detail(step,countdown)}</small>{/if}</li>{/each}</ul>
<details class="setup-details"><summary>Details · {job.events?.length || 0} events</summary><ol class="setup-events">{#each job.events || [] as event}<li><time>{new Date(event.at).toLocaleTimeString()}</time><span>{event.message}</span></li>{/each}</ol><FollowingLog output={job.output || ''} label="Provisioning output"/></details>
</section>
<style>.setup-head{display:flex;align-items:center;gap:10px}.setup-head h2{margin:0}.setup-head>button{margin-left:auto}.setup-status{padding:2px 8px;border-radius:4px;background:var(--accent-soft);color:var(--accent);font-size:11px;font-weight:550}.setup-status.done{background:var(--success-soft);color:var(--success)}.setup-status.bad{background:var(--danger-soft);color:var(--danger)}.setup-panel progress{width:100%;margin:14px 0 0}.setup-steps{list-style:none;display:flex;flex-wrap:wrap;gap:8px 22px;margin:14px 0 0;padding:0;font-size:12px}.setup-steps li{display:flex;align-items:center;gap:6px;color:var(--muted)}.setup-steps li.complete,.setup-steps li.running{color:var(--ink)}.setup-steps li.failed{color:var(--danger)}.setup-steps .mark{display:inline-flex;align-items:center;justify-content:center;width:16px;height:16px;border-radius:50%;border:1.5px solid var(--border)}.setup-steps li.complete .mark{border:0;background:var(--success-soft);color:var(--success)}.setup-steps li.running .mark{border-color:var(--accent)}.setup-steps li.failed .mark{border-color:var(--danger)}.setup-steps .mark :global(.ui-icon){width:11px;height:11px}.setup-steps small{color:var(--muted)}.setup-details{margin-top:14px;font-size:12px}.setup-details summary{cursor:pointer;color:var(--muted)}.setup-events{list-style:none;padding:0;margin:10px 0 12px;display:grid;gap:4px}.setup-events li{display:flex;gap:14px}.setup-events time{color:var(--muted);min-width:90px}</style>
