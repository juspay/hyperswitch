<script>
import Icon from './Icon.svelte';
import SettingsArt from './home/SettingsArt.svelte';
import ScenarioArt from './home/ScenarioArt.svelte';
import FixtureArt from './home/FixtureArt.svelte';
import RunArt from './home/RunArt.svelte';
import ResultsArt from './home/ResultsArt.svelte';

// Each trail runs from the previous drawing to this one, on a grid 1040 units wide.
const steps=[
  {section:'settings',title:'Connect your stack',art:SettingsArt,trail:{from:520,to:280,height:72},
    text:'Point the console at your Router, PM service, database and Superposition. Then set your configurations, results limits and Grafana panels.'},
  {section:'scenarios',title:'Plan the test',art:ScenarioArt,trail:{from:280,to:670,height:84,end:94},
    text:'Shape the load, and choose what fails and when. Then mix payment flows and split them across connectors.'},
  {section:'fixtures',title:'Set the stage',art:FixtureArt,trail:{from:670,to:280,height:84},
    text:'Create the merchants and connector accounts your scenario needs, or import existing fixtures.'},
  {section:'performance',title:'Run it and watch',art:RunArt,trail:{from:280,to:760,height:96},
    text:'Start with a smoke test, then run the full load. Follow TPS, latency and errors live. Embed your own Grafana panels here, or keep using your existing monitoring dashboards alongside.'},
  {section:'results',title:'Prove it held up',art:ResultsArt,trail:{from:760,to:280,height:96},
    text:'Check latency, HTTP errors and recovery time against your limits. Then reconcile recorded payments with the database to find any that are missing or mismatched.'}
];
const path=({from,to,height,end=height})=>`M${from} 0C${from} ${end*.88} ${to} ${end*.12} ${to} ${end}`;
</script>

{#snippet trail(shape)}<svg class="trail" viewBox={`0 0 1040 ${shape.height}`} aria-hidden="true"><path d={path(shape)}/></svg>{/snippet}

<svelte:head><title>Testbench</title></svelte:head>
<main>
  <section class="hero">
    <h1>See how payments hold up under load and failure</h1>
    <p>Follow one test from plan to proof: a database failover while payments are running.</p>
    <a class="button" href="/scenarios?view=new">New scenario</a>
  </section>
  <ol>
    {#each steps as step,i}
      <li>
        {@render trail(step.trail)}
        <div class="step" class:flip={i%2===1}>
          <div class="copy"><span class="section"><Icon name={step.section}/>{step.section[0].toUpperCase()+step.section.slice(1)}</span><h2>{step.title}</h2><p>{step.text}</p></div>
          <div class="art"><step.art/></div>
        </div>
      </li>
    {/each}
  </ol>
  {@render trail({from:280,to:520,height:84})}
  <section class="finish">
    <div class="recap" aria-hidden="true">{#each steps as step}<span><Icon name={step.section} size={18}/></span>{/each}</div>
    <h2>Ready to run your first test?</h2>
    <p>Start from a default scenario, such as Steady load, or build your own.</p>
    <a class="button" href="/scenarios">Get Started<Icon name="arrow"/></a>
  </section>
</main>

<style>
main{max-width:1104px;padding:64px 32px 88px}
.hero{text-align:center;margin-bottom:28px}.hero h1{max-width:620px;margin:0 auto;font-size:40px;line-height:1.15;letter-spacing:-.035em;text-wrap:balance}.hero p{max-width:470px;margin:16px auto 26px;font-size:16px;color:var(--muted);text-wrap:balance}
.button{min-height:40px;padding:9px 17px;font-size:14px}
.finish{padding:44px 32px 48px;text-align:center;background:var(--surface);border:1px solid #dbe2ec;border-radius:16px}.finish h2{margin:22px 0 8px;font-size:26px;line-height:1.25;letter-spacing:-.025em}.finish p{margin:0 0 26px;font-size:15px;color:var(--muted)}.finish .button{min-height:44px;padding:11px 20px;font-size:15px}
.recap{display:flex;justify-content:center;align-items:center;gap:40px}.recap span{position:relative;display:grid;place-items:center;width:44px;height:44px;border:1px solid #c9defa;border-radius:50%;background:#f3f8ff;color:var(--accent)}.recap span+span::before{content:'';position:absolute;right:calc(100% + 7px);top:50%;width:26px;border-top:1.75px dashed #9dbff0}
ol{list-style:none;margin:0;padding:0}
.step{display:grid;grid-template-columns:53.846% minmax(0,1fr);column-gap:7.692%;align-items:center}.step.flip{grid-template-columns:minmax(0,1fr) 53.846%}
.art,.copy{grid-row:1;min-width:0}.art{grid-column:1}.copy{grid-column:2}.flip .art{grid-column:2}.flip .copy{grid-column:1}
.section{display:flex;align-items:center;gap:8px;font-size:13px;font-weight:550;color:var(--accent)}.copy h2{margin:10px 0 8px;font-size:26px;line-height:1.25;letter-spacing:-.025em}.copy p{max-width:370px;margin:0;font-size:15px;line-height:1.65;color:var(--muted)}
.trail,.art :global(svg){display:block;width:100%;height:auto;overflow:visible}
.trail path{fill:none;stroke:var(--accent);stroke-width:1.75;stroke-dasharray:5 6;animation:trail 1.6s linear infinite}@keyframes trail{to{stroke-dashoffset:-22}}
.art :global(text){font-size:13px;fill:var(--muted)}.art :global(text.strong){font-weight:600;fill:var(--ink)}.art :global(text.small){font-size:12px;fill:#7c899b}.art :global(text.warning){font-size:12px;font-weight:500;fill:var(--warning)}
.art :global(.beat){animation:beat 2.4s ease-in-out infinite}@keyframes beat{50%{opacity:.35}}
@media(max-width:760px){main{padding:44px 16px 56px}.hero{margin-bottom:44px}.hero h1{font-size:30px}.hero p{font-size:15px}.trail{display:none}.step,.step.flip{display:flex;flex-direction:column;align-items:stretch;gap:18px;margin-bottom:52px}.copy p{max-width:none}.finish{padding:32px 20px 36px}.finish h2{font-size:22px}.recap{gap:16px}.recap span{width:40px;height:40px}.recap span+span::before{width:8px;right:calc(100% + 4px)}}
@media(prefers-reduced-motion:reduce){.trail path,.art :global(.beat){animation:none}}
</style>
