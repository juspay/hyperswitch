<script>
import {curve,fault,plannedLoad} from './curves.mjs';
const layers=[
  {top:226,title:'Connectors',lines:['Dummy or real,','split by traffic %']},
  {top:124,title:'Flow mix',lines:['Guest payment, SDK','checkout and more']},
  {top:22,title:'Timeline',lines:['Hold, ramp and','fault stages']}
];
const flat=top=>`matrix(1.5 .64 -1.5 .64 190 ${top})`;
const connectors=[[15,15,1],[54,15,.6],[15,54,.35]];
const flows=[{y:32,width:58,fill:'#0967e8'},{y:53,width:38,fill:'#6ba3f1'},{y:74,width:22,fill:'#bfd7fa'}];
const load=curve(plannedLoad,{x:0,y:-46,width:84,height:46,samples:50});
</script>
<svg viewBox="0 0 560 366" role="img" aria-label="A scenario has three layers: a timeline, a flow mix and connectors">
  {#each layers as layer}
    <rect transform={flat(layer.top+7)} width="100" height="100" rx="7" fill="#dfe6f0"/>
    <rect transform={flat(layer.top)} width="100" height="100" rx="7" fill="#fff" stroke="#c9d3e0" stroke-width=".7"/>
    <g transform={flat(layer.top)}>
      {#if layer.title==='Connectors'}
        {#each connectors as [x,y,opacity]}<rect {x} {y} width="31" height="31" rx="5" fill="#edf4ff" stroke="#7fb0f3" stroke-width=".9"/><circle cx={x+15.5} cy={y+15.5} r="5.5" fill="#0967e8" {opacity}/>{/each}
        <rect x="54" y="54" width="31" height="31" rx="5" fill="none" stroke="#c3cedb" stroke-width=".9" stroke-dasharray="3 3"/>
      {:else if layer.title==='Flow mix'}
        {#each flows as {y,width,fill}}<rect x="26" {y} {width} height="12" rx="4" {fill}/>{/each}
      {:else}
        <path d="M50 92V8" stroke="#d5dde8"/><path d="M24 92V8M76 92V8" stroke="#eef2f7" stroke-width=".8"/>
      {/if}
    </g>
    {#if layer.title==='Timeline'}
      <g transform={`matrix(1.5 -.64 0 1 127 ${layer.top+90.9})`}>
        <rect x={84*fault.start} y="-54" width={84*(fault.end-fault.start)} height="54" rx="2" fill="#fbdfb0" opacity=".75"/>
        <path d={load.area} fill="#0967e81c"/><path d={load.line} fill="none" stroke="#2f7be6" stroke-width="1.5" stroke-linecap="round"/>
      </g>
    {/if}
  {/each}
  {#each layers as {top,title,lines}}
    <path d={`M318 ${top+64}H384`} stroke="#c3cedb"/><circle cx="313" cy={top+64} r="4.5" fill="#fff" stroke="#9dbff0"/><circle cx="313" cy={top+64} r="1.75" fill="#0967e8"/>
    <text class="strong" x="394" y={top+68.5}>{title}</text>{#each lines as line,i}<text x="394" y={top+88+i*18}>{line}</text>{/each}
  {/each}
</svg>
