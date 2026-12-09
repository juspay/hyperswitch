<script>
import {panelKey} from './grafana-panels.mjs';
// Which of the Grafana panels from Settings show on Performance for runs on this
// fixture set. `value` is null for all panels, otherwise the chosen panel keys.
export let panels=[];export let value=null;export let disabled=false;
$: chosen=value===null?panels.map(panelKey):value;
$: summary=!panels.length?'None configured':value===null?`All ${panels.length} ${panels.length===1?'panel':'panels'}`:`${value.length} of ${panels.length} panels`;
function toggle(key,checked){
  const next=panels.map(panelKey).filter(k=>k===key?checked:chosen.includes(k));
  value=next.length===panels.length?null:next;
}
const openGrafanaSettings=()=>window.dispatchEvent(new CustomEvent('console-settings',{detail:{section:'grafana'}}));
</script>
<details class="fixture-panels"><summary><h2>Grafana panels</h2><span>{summary}</span></summary>
{#if panels.length}
<p>Panels shown on Performance for runs that use this fixture set.</p>
<label class="choice all"><input type="checkbox" {disabled} checked={value===null} onchange={e=>value=e.currentTarget.checked?null:[]}/>Show all</label>
<div class="choices">{#each panels as panel (panelKey(panel))}{@const key=panelKey(panel)}<label class="choice"><input type="checkbox" {disabled} checked={chosen.includes(key)} onchange={e=>toggle(key,e.currentTarget.checked)}/>{panel.title||`Panel ${panel.panelId}`}</label>{/each}</div>
{:else}
<p>No Grafana panels yet. <button type="button" class="quiet" onclick={openGrafanaSettings}>Add Grafana panels</button></p>
{/if}
</details>
<style>
.fixture-panels{grid-column:1/-1;border-top:1px solid var(--border);padding-top:16px}.fixture-panels summary{display:flex;align-items:baseline;gap:10px;cursor:pointer}.fixture-panels summary h2{display:inline}.fixture-panels summary span{margin-left:auto;font-size:12px;color:var(--muted)}.fixture-panels>p{font-size:12px;color:var(--muted);margin:6px 0 12px}
.choices{display:grid;grid-template-columns:repeat(auto-fill,minmax(240px,1fr));gap:8px 24px}.choice{display:flex;align-items:center;gap:8px;font-size:13px;font-weight:400;color:var(--ink);cursor:pointer}.choice input{width:16px;min-height:16px;height:16px;margin:0;padding:0;flex:none}.choice.all{margin-bottom:12px;font-weight:550}
</style>
