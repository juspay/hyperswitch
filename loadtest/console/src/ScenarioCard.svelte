<script>
import {tick} from 'svelte';
import Icon from './Icon.svelte';
import {formatDuration} from './duration.mjs';
import {flowLabel} from './flow-catalog.mjs';
import {connectorCatalog,defaultConnectorPlan} from './connector-config.mjs';
import {scenarioOverview,stageClock} from './scenario-overview.mjs';

export let profile, targets, fixture, onDelete, onSelect;
let menu, summary, traffic, trigger, cancelButton;
let mixOpen=false, pinned=false, confirming=false, deleting=false, error='';
$: overview=scenarioOverview(profile,targets);
$: connectors=(profile.connectors ?? defaultConnectorPlan()).mix;
$: flows=profile.scenarios;
$: query='profile='+encodeURIComponent(profile.id);
$: editHref='/scenarios?view=edit&'+query;
$: mixId='mix-'+profile.id;

function closeMix(){mixOpen=false;pinned=false;}
function outside(event){
  if(menu?.open&&!menu.contains(event.target))menu.open=false;
  if(mixOpen&&!traffic?.contains(event.target))closeMix();
}
function escape(event){
  if(event.key!=='Escape')return;
  closeMix();
  if(menu?.open){menu.open=false;summary.focus();}
}
async function askDelete(){
  menu.open=false;confirming=true;error='';
  await tick();cancelButton.focus();
}
async function remove(){
  deleting=true;
  try{await onDelete(profile.id);}catch(e){error=e.message;}
  finally{deleting=false;}
}
</script>

<svelte:window onpointerdown={outside} onkeydown={escape}/>
<article class="scenario-card">
  <div class="plan">
    <h3><a href={editHref} onclick={()=>onSelect(profile.id)}>{profile.name}</a></h3>
    <div class="labels" aria-label="Scenario configuration">
      <span>{profile.mode==='tenancy'?`Tenancy · ${profile.merchantCount.toLocaleString()} merchants`:'Single'}</span>
      <span>{profile.totalRps.toLocaleString()} TPS peak</span>
      <span>{formatDuration(profile.durationSeconds)} total</span>
      {#if overview.faults}<span class="fault">{overview.faults} {overview.faults===1?'fault':'faults'}</span>{/if}
      {#each overview.providers as provider}<span>{provider}</span>{/each}
    </div>
    <ol class="stages" aria-label={profile.name+' timeline'}>
      {#each overview.steps as step}
        <li class:fault={step.fault}><time datetime={'PT'+step.at+'S'}>{stageClock(step.at)}</time><span>{step.label}</span></li>
      {/each}
    </ol>
  </div>
  <div class="side">
    <details class="action-menu" bind:this={menu} onfocusout={event=>{if(event.relatedTarget&&!menu.contains(event.relatedTarget))menu.open=false;}}>
      <summary bind:this={summary} aria-label={'Actions for '+profile.name}><svg aria-hidden="true" width="24" height="16" viewBox="0 0 24 16" fill="currentColor">
          <circle cx="4" cy="8" r="2"/><circle cx="12" cy="8" r="2"/><circle cx="20" cy="8" r="2"/>
        </svg></summary>
      <div class="menu-popover">
        <a href={fixture?`/performance?${query}&fixtures=${encodeURIComponent(fixture.id)}`:`/fixtures?${query}`}>{fixture?'Test performance':'Create fixtures'}</a>
        <a href={profile.isDefault?`/scenarios?view=new&${query}`:editHref} onclick={()=>onSelect(profile.id)}>{profile.isDefault?'Use template':'Edit scenario'}</a>
        {#if !profile.isDefault}<button type="button" class="quiet delete" onclick={askDelete}>Delete scenario</button>{/if}
      </div>
    </details>
    <div class="traffic" role="group" aria-label="Traffic mix" bind:this={traffic} onpointerleave={()=>{if(!pinned&&!trigger.matches(':focus-visible'))closeMix();}}>
      <button type="button" class="mix-trigger" bind:this={trigger} aria-controls={mixId} aria-expanded={mixOpen}
        onpointerenter={e=>{if(e.pointerType==='mouse')mixOpen=true;}}
        onfocus={()=>{if(trigger.matches(':focus-visible'))mixOpen=true;}} onblur={closeMix}
        onclick={()=>{pinned=!pinned;mixOpen=pinned;}}>
        {flows.length} {flows.length===1?'flow':'flows'} · {connectors.length} {connectors.length===1?'connector':'connectors'}
        <Icon name="chevron" size={12}/>
      </button>
      <div id={mixId} class="reveal" class:expanded={mixOpen} inert={!mixOpen}>
        <div class="clip"><dl class="mix">
          <div><dt>Flows</dt>{#each flows as flow}<dd>{flow.name&&flow.name!==flow.scenario?flow.name:flowLabel(flow.scenario)} <span>{flow.weight}%</span></dd>{/each}</div>
          <div><dt>Connectors</dt>{#each connectors as row}<dd>{connectorCatalog.find(item=>item.id===row.connector)?.label || row.connector} <span>{row.weight}%</span></dd>{/each}</div>
        </dl></div>
      </div>
    </div>
  </div>
  {#if confirming}
    <div class="confirmation">
      <strong>Delete {profile.name}?</strong>
      <button type="button" class="secondary" bind:this={cancelButton} disabled={deleting} onclick={()=>{confirming=false;summary.focus();}}>Cancel</button>
      <button type="button" class="danger" disabled={deleting} onclick={remove}>{deleting?'Deleting…':'Delete scenario'}</button>
      {#if error}<span class="invalid" role="alert">{error}</span>{/if}
    </div>
  {/if}
</article>

<style>
.scenario-card{position:relative;display:grid;grid-template-columns:minmax(0,1fr) clamp(190px,28%,280px);align-items:start;gap:0 clamp(16px,4vw,52px);padding:17px 20px;border:1px solid var(--border);border-radius:var(--radius);background:var(--surface)}
.plan,.side{min-width:0}.plan h3{margin:0;font-size:16px;overflow-wrap:anywhere}.plan h3 a{color:var(--ink);text-decoration:none}.plan h3 a:hover{color:var(--accent);text-decoration:none}
.labels{display:flex;flex-wrap:wrap;gap:5px;margin-top:6px}.labels span{padding:2px 6px;border:1px solid var(--border);border-radius:4px;background:var(--surface-muted);color:var(--muted);font-size:11px}.labels .fault{background:var(--warning-soft);color:var(--warning)}
.stages{display:flex;list-style:none;margin:13px 0 0;padding:0;max-width:560px;overflow-x:auto}
.stages li{position:relative;flex:1 0 82px;min-width:0;padding-right:8px;overflow-wrap:anywhere;color:var(--ink);font-size:12px}.stages li:last-child{flex:0 0 60px}
.stages time{display:block;font:500 11px/16px var(--font,sans-serif);color:var(--muted);font-variant-numeric:tabular-nums}.stages time::after{content:'';display:block;width:6px;height:6px;margin:5px 0;border-radius:50%;background:var(--subtle)}
.stages li:not(:last-child)::after{content:'';position:absolute;top:23px;left:6px;right:0;height:1px;background:var(--border)}.stages li.fault time::after{background:var(--warning)}
.side{display:grid;align-content:start}.side .action-menu{justify-self:end;padding:0;border:0;margin:0}.action-menu>summary,.action-menu[open]>summary{min-height:36px;width:42px;margin:0;padding:4px;color:var(--ink)}
.action-menu>summary:hover,.action-menu[open]>summary{color:var(--accent);background:var(--accent-soft)}
.menu-popover a{display:block;padding:8px 10px;color:var(--ink);font-size:12px;text-decoration:none}.menu-popover a:hover{background:var(--surface-muted)}.menu-popover .delete{color:var(--danger)}
.mix-trigger{min-height:26px;padding:2px 0;gap:5px;background:transparent;border:0;color:var(--muted);font-size:12px;box-shadow:none}.mix-trigger:hover{color:var(--ink);background:transparent}.mix-trigger :global(svg){transform:rotate(90deg)}.mix-trigger[aria-expanded=true] :global(svg){transform:rotate(-90deg)}
.reveal{display:grid;grid-template-rows:0fr;visibility:hidden;opacity:0;transition:grid-template-rows 220ms ease,opacity 160ms ease,visibility 0s linear 220ms}
.reveal.expanded{grid-template-rows:1fr;visibility:visible;opacity:1;transition-delay:0s}.clip{min-height:0;overflow:hidden}
.mix{display:grid;grid-template-columns:minmax(0,1.25fr) minmax(0,1fr);gap:12px;margin:0;padding:5px 0 2px;font-size:12px;line-height:1.65}.mix dt{color:var(--ink);font-weight:600}.mix dd{margin:0;color:var(--muted);overflow-wrap:anywhere}.mix dd span{white-space:nowrap}
.confirmation{grid-column:1/-1;display:flex;align-items:center;flex-wrap:wrap;gap:8px;margin-top:12px}
@media(max-width:750px){.scenario-card{grid-template-columns:minmax(0,1fr);gap:7px;padding:14px}.plan h3{padding-right:30px}.side .action-menu{position:absolute;top:12px;right:12px}}
@media(prefers-reduced-motion:reduce){.reveal{transition:none}}
</style>
