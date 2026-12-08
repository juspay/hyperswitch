<script>
import {onMount} from 'svelte';
import {curve,fault,liveErrors,liveLatency,liveLoad} from './curves.mjs';
const end=.9,plot={x:24,y:186,width:512,height:124};
const load=curve(liveLoad,{...plot,end,samples:110});
const faultX=plot.x+plot.width*fault.start,faultWidth=plot.width*(fault.end-fault.start);
const panels=[{label:'Successful TPS',fn:liveLoad,color:'#4c9a70'},{label:'Server-side latency',fn:liveLatency,color:'#4a86dd'},{label:'HTTP errors',fn:liveErrors,color:'#cf9440'}]
  .map(({label,fn,color},i)=>({label,color,x:24+i*174,...curve(fn,{x:37+i*174,y:94,width:138,height:32,end,samples:70})}));
let svg,state='';
// The run draws itself once, when it scrolls into view. Without JavaScript it is simply complete.
onMount(()=>{
  state='waiting';
  const observer=new IntersectionObserver(([entry])=>{if(entry.isIntersecting){state='playing';observer.disconnect();}},{threshold:.45});
  observer.observe(svg);
  return()=>observer.disconnect();
});
</script>
<svg bind:this={svg} class={state} viewBox="0 0 560 340" role="img" aria-label="A running test: successful TPS drops during a database failover, then recovers">
  <defs><clipPath id="home-run-reveal"><rect class="reveal" x="0" y="50" width="560" height="290"/></clipPath></defs>
  <rect x=".5" y="4.5" width="559" height="330" rx="12" fill="#fff" stroke="#dbe2ec"/>
  <circle class="beat" cx="31" cy="34" r="4" fill="#3a9a68"/><text class="strong" x="43" y="38.5">Running</text>
  <rect x={faultX} y={plot.y-6} width={faultWidth} height={plot.height+6} rx="5" fill="#fef6e8"/><text class="warning" x={faultX+faultWidth/2} y={plot.y-15} text-anchor="middle">Database failover</text>
  <text class="strong" x={plot.x} y={plot.y-15}>Load timeline</text>
  <path d={`M${plot.x} ${plot.y+plot.height*.6}H${plot.x+plot.width}`} stroke="#eef2f7"/><path d={`M${plot.x} ${plot.y+plot.height}H${plot.x+plot.width}`} stroke="#dbe2ec"/>
  {#each panels as {x,label}}<rect {x} y="60" width="164" height="78" rx="8" fill="#fbfcfe" stroke="#e8edf4"/><text x={x+13} y="82">{label}</text>{/each}
  <g clip-path="url(#home-run-reveal)" fill="none" stroke-linecap="round" stroke-linejoin="round">
    {#each panels as {line,area,color}}<path d={area} fill={color+'12'}/><path d={line} stroke={color} stroke-width="1.25"/>{/each}
    <path d={load.area} fill="#0967e80d"/><path d={load.line} stroke="#2f7be6" stroke-width="1.6"/>
  </g>
  <g class="tip"><circle cx={load.last.x} cy={load.last.y} r="7" fill="#0967e8" opacity=".12"/><circle cx={load.last.x} cy={load.last.y} r="3" fill="#0967e8" stroke="#fff" stroke-width="1.25"/></g>
</svg>
<style>
.waiting .reveal{transform:scaleX(0)}.waiting .tip{opacity:0}.reveal{transform-origin:0 0}.playing .reveal{transition:transform 2.8s cubic-bezier(.4,0,.3,1)}.playing .tip{transition:opacity .3s 2.7s}
@media(prefers-reduced-motion:reduce){.waiting .reveal{transform:none}.waiting .tip{opacity:1}.playing .reveal,.playing .tip{transition:none}}
</style>
