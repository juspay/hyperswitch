<script>
import {onMount} from 'svelte';
import {refreshAll} from '$app/navigation';
import {pageStore} from './page-stores.mjs';const page=pageStore();
import {api} from './api.js';
import {connectorSet} from './connector-config.mjs';
import Icon from './Icon.svelte';
import ProfileEditor from './ProfileEditor.svelte';
import ScenarioCard from './ScenarioCard.svelte';

export let data;
let selectedId=data.profileId;
$: profiles=data.profiles.filter(profile=>!profile.archived);
$: saved=profiles.filter(profile=>!profile.isDefault);
$: defaults=profiles.filter(profile=>profile.isDefault);
$: view=$page.url.searchParams.get('view');
$: source=profiles.find(profile=>profile.id===$page.url.searchParams.get('profile'));
$: copying=source||profiles.find(profile=>profile.id===selectedId)||profiles[0]||data.profileTemplate;
$: newScenarioHref=copying?.id?`/scenarios?view=new&profile=${encodeURIComponent(copying.id)}`:'/scenarios?view=new';
onMount(()=>{
  const refresh=()=>refreshAll();
  window.addEventListener('console-connections-saved',refresh);
  return ()=>window.removeEventListener('console-connections-saved',refresh);
});
function readyFixture(profile){
  const expected=JSON.stringify(connectorSet(profile.connectors));
  return data.fixtures.find(set=>set.status==='ready'&&set.compatible&&set.mode===profile.mode
    &&set.merchant_count===profile.merchantCount&&JSON.stringify(set.connectors||['stripe_test'])===expected);
}
async function remove(id){
  await api.deleteProfile(id);
  await refreshAll();
}
function select(id){selectedId=id;}
</script>

<svelte:head><title>Scenarios · Testbench</title></svelte:head>
<main>
{#if view==='new'||view==='edit'&&source}
  {#key `${view}:${copying.id}`}<ProfileEditor profile={view==='new'?copying:source} creating={view==='new'}/>{/key}
{:else}
  <section class="library">
    <div class="section-head"><h1>Scenarios</h1><a class="button" href={newScenarioHref}><Icon name="plus"/> New scenario</a></div>
    {#if view==='edit'&&!source}<p class="message error">Scenario not found. Choose a saved scenario below.</p>{/if}
    <h2>Saved scenarios</h2>
    <div class="cards">
      {#each saved as profile (profile.id)}
        <ScenarioCard {profile} targets={data.targets} fixture={readyFixture(profile)} onSelect={select} onDelete={remove}/>
      {:else}
        <p class="muted">No saved scenarios yet. Create one or use a default below.</p>
      {/each}
    </div>
    {#if defaults.length}
      <details class="defaults" open={!saved.length}>
        <summary>Default scenarios ({defaults.length})</summary>
        <div class="cards">
          {#each defaults as profile (profile.id)}
            <ScenarioCard {profile} targets={data.targets} fixture={readyFixture(profile)} onSelect={select} onDelete={remove}/>
          {/each}
        </div>
      </details>
    {/if}
  </section>
{/if}
</main>

<style>
.library{max-width:1040px}.library h2,.defaults>summary{font-size:14px;font-weight:600;color:var(--muted)}.library h2{margin:0 0 9px}
.cards{display:grid;gap:10px}.defaults{margin-top:18px;border:0;padding:0;background:transparent}.defaults[open]>summary{margin-bottom:10px}
</style>
