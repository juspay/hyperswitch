<script>
  import Icon from './Icon.svelte';
  import {flowLabel} from './flow-catalog.mjs';
  import {flowSteps,stepBody,editedSteps,validateFlowRequests,runValues,missingInputs} from './flow-requests.mjs';
  // Every API request each flow sends, with an editable body. Network-token
  // fields are typed into the bodies; empty ones show in red.
  export let flows;
  export let disabled=false;
  let open=new Set(),seen=new Set(),editing=null,text='',error='';

  $: rows=flows.map((flow,index)=>({flow,index,steps:flowSteps(flow.scenario),missing:missingInputs(flow),edited:new Set(editedSteps(flow))})).filter(row=>row.steps);
  const key=(index,id)=>`${index}:${id}`;
  // Requests with empty fields start open, so they are found without hunting.
  $: for(const row of rows)for(const m of row.missing)if(!seen.has(key(row.index,m.step))){seen.add(key(row.index,m.step));open.add(key(row.index,m.step));open=new Set(open);}
  const toggle=id=>{open.has(id)?open.delete(id):open.add(id);open=new Set(open);};
  const escape=value=>value.replace(/&/g,'&amp;').replace(/</g,'&lt;').replace(/>/g,'&gt;').replace(/"/g,'&quot;');
  // Run values show grey; empty fields to fill in show red.
  const highlight=(body,empty)=>escape(JSON.stringify(body,null,2))
    .replace(/\{\{([a-z_]+)\}\}/g,(match,name)=>`<span class="run-value" title="${escape(runValues[name]||'Filled in during the run')}">${match}</span>`)
    .replace(/^(\s*&quot;([a-z_]+)&quot;: )&quot;&quot;/gm,(match,lead,field)=>empty.has(field)?`${lead}<span class="empty" title="Required">&quot;&quot;</span>`:match);
  function edit(row,step){editing=key(row.index,step.id);text=JSON.stringify(stepBody(row.flow,step.id),null,2);error='';}
  function apply(row,step){
    let body;
    try{body=JSON.parse(text);}catch(e){error=`That isn't valid JSON: ${e.message}`;return;}
    const flow=flows[row.index],requests={...(flow.requests||{}),[step.id]:body};
    try{
      const kept=validateFlowRequests({...flow,requests},flowLabel(flow.scenario));
      if(kept)flow.requests=kept;else delete flow.requests;
    }catch(e){error=e.message;return;}
    flows=flows;editing=null;error='';
  }
  function reset(row,step){const flow=flows[row.index];if(!flow.requests)return;delete flow.requests[step.id];if(!Object.keys(flow.requests).length)delete flow.requests;flows=flows;if(editing===key(row.index,step.id))editing=null;}
</script>

<div class="requests">
  {#each rows as row (row.flow.name)}
    <section class="flow" aria-labelledby={`requests-${row.index}`}>
      <h3 id={`requests-${row.index}`}>{flowLabel(row.flow.scenario)}<span class="weight">{Number(row.flow.weight)||0}%</span></h3>
      <ol>
        {#each row.steps as step (step.id)}
          {@const id=key(row.index,step.id)}
          {@const empty=row.missing.filter(m=>m.step===step.id)}
          <li class:open={open.has(id)}>
            <button type="button" class="step" aria-expanded={open.has(id)} onclick={()=>toggle(id)}>
              <Icon name="chevron" size={12}/><span class="method">{step.method}</span><span class="path">{step.path}</span><small>{step.service==='pm'?'PM service':'Router'}</small>
              {#if empty.length}<span class="badge empty-badge">{empty.length} to fill in</span>{:else if row.edited.has(step.id)}<span class="badge">Edited</span>{/if}
            </button>
            {#if open.has(id)}
              <div class="body">
                {#if step.body==null}<p class="muted">No request body.</p>
                {:else if editing===id}
                  <div class="toolbar"><span class="muted">Keep values in {'{{ }}'} to fill them in during the run.</span><span class="actions"><button type="button" class="secondary" onclick={()=>{editing=null;error='';}}>Cancel</button><button type="button" {disabled} onclick={()=>apply(row,step)}>Apply</button></span></div>
                  {#if error}<p class="invalid" role="alert">{error}</p>{/if}
                  <textarea aria-label={`${step.method} ${step.path} body`} rows={Math.min(24,text.split('\n').length+1)} spellcheck="false" bind:value={text} {disabled}></textarea>
                {:else}
                  <div class="toolbar">
                    <span class="muted">{empty.length?'Fill in the red fields.':'Grey values are filled in during the run.'}{empty.some(m=>m.secret)?' The token and cryptogram are stored encrypted.':''}</span>
                    <span class="actions">{#if row.edited.has(step.id)}<button type="button" class="secondary" {disabled} onclick={()=>reset(row,step)}>Reset</button>{/if}<button type="button" class="secondary" {disabled} onclick={()=>edit(row,step)}>Edit</button></span>
                  </div>
                  <pre>{@html highlight(stepBody(row.flow,step.id),new Set(empty.map(m=>m.path.split('.').at(-1))))}</pre>
                {/if}
              </div>
            {/if}
          </li>
        {/each}
      </ol>
    </section>
  {:else}
    <p class="muted">Add a flow to see its requests.</p>
  {/each}
</div>

<style>
  .requests{margin-top:14px;display:grid;gap:16px}
  h3{display:flex;align-items:baseline;gap:8px;margin:0 0 4px;font-size:13px}
  .weight{color:var(--muted);font-weight:400;font-size:12px}
  ol{list-style:none;margin:0;padding:0;display:grid;gap:2px}
  .step{--button-bg:transparent;--button-fg:var(--ink);--button-border:transparent;--button-hover-bg:var(--hover-bg);--button-hover-fg:var(--ink);--button-hover-border:transparent;
    display:flex;align-items:center;width:100%;justify-content:flex-start;gap:10px;min-height:0;padding:7px 8px;border-radius:6px;font-weight:400;font-size:12px;text-align:left;white-space:normal}
  .step :global(.ui-icon){flex:none;color:var(--muted);transition:transform .14s}
  .step[aria-expanded="true"] :global(.ui-icon){transform:rotate(90deg)}
  .method{min-width:36px;font:600 11px ui-monospace,SFMono-Regular,Menlo,monospace;color:var(--muted)}
  .path{font-family:ui-monospace,SFMono-Regular,Menlo,monospace;overflow-wrap:anywhere}
  .step small{font-size:11px;color:var(--muted)}
  .badge{margin-left:auto;padding:2px 7px;border-radius:4px;background:var(--accent-soft);color:var(--accent);font-size:11px;font-weight:500;white-space:nowrap}
  .empty-badge{background:var(--danger-soft);color:var(--danger)}
  .body{padding:4px 8px 12px 30px}
  pre,textarea{margin:0;padding:12px 14px;border:0;border-radius:6px;background:var(--surface-muted);font:12px/1.55 ui-monospace,SFMono-Regular,Menlo,monospace;white-space:pre;overflow:auto;max-height:420px}
  textarea{width:100%;border:1px solid var(--border);background:var(--surface);resize:vertical}
  pre :global(.run-value){color:var(--muted)}
  pre :global(.empty){padding:0 3px;border-radius:3px;background:var(--danger-soft);color:var(--danger);font-weight:600}
  .toolbar{display:flex;align-items:center;gap:12px;margin-bottom:8px;font-size:12px}
  .actions{display:flex;gap:8px;margin-left:auto;justify-content:flex-end}
  .actions button{min-height:28px;padding:4px 10px;font-size:12px}
  .invalid{margin:0 0 8px;font-size:12px}
  .muted{color:var(--muted)}
</style>
