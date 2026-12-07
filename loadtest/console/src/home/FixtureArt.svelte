<script>
const raised=lift=>`matrix(1.9 .8 -1.9 .8 280 ${18-lift})`;
// Twelve merchants are ready, one is being created and three are still to come.
const tiles=Array.from({length:16},(_,i)=>({x:8+i%4*22,y:8+Math.floor(i/4)*22,height:i<12?10:i===12?5:0}));
const sides=height=>Array.from({length:Math.ceil(height/2)},(_,i)=>i*2);
const stages=[[['Merchants'],'done'],[['Superposition','defaults'],'done'],[['Service refresh'],'current'],[['Readiness'],'next']];
</script>
<svg viewBox="0 0 560 306" role="img" aria-label="Merchants being created, followed by Superposition defaults, a service refresh and a readiness check">
  <rect transform={raised(-8)} width="100" height="100" rx="6" fill="#dfe6f0"/><rect transform={raised(0)} width="100" height="100" rx="6" fill="#fff" stroke="#c9d3e0" stroke-width=".6"/>
  {#each tiles as {x,y,height}}
    {#if height}
      {#each sides(height) as lift}<rect transform={raised(lift)} {x} {y} width="18" height="18" rx="3" fill="#a9c9f6"/>{/each}
      <g transform={raised(height)}><rect {x} {y} width="18" height="18" rx="3" fill="#edf4ff" stroke="#8fb9f4" stroke-width=".5"/><rect x={x+4} y={y+4.5} width="10" height="3" rx="1.5" fill="#0967e8"/><rect x={x+4} y={y+10} width="6" height="3" rx="1.5" fill="#9dc2f5"/></g>
    {:else}<rect transform={raised(0)} {x} {y} width="18" height="18" rx="3" fill="#fafbfd" stroke="#c3cedb" stroke-width=".6" stroke-dasharray="2 2"/>{/if}
  {/each}
  <path d="M70 246H490" stroke="#d5dde8" stroke-width="1.5"/><path d="M70 246H350" stroke="#7dbb98" stroke-width="1.5"/>
  {#each stages as [lines,state],i}
    {@const x=70+i*140}
    <circle cx={x} cy="246" r="9" fill={state==='done'?'#eef9f2':'#fff'} stroke={state==='done'?'#7dbb98':state==='current'?'#9dbff0':'#d5dde8'}/>
    {#if state==='done'}<path d={`M${x-3.5} 246.2l2.6 2.6 4.6-5.2`} fill="none" stroke="#24764d" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"/>
    {:else if state==='current'}<circle class="beat" cx={x} cy="246" r="3.5" fill="#0967e8"/>{/if}
    {#each lines as line,row}<text class:strong={state==='current'} {x} y={276+row*17} text-anchor="middle">{line}</text>{/each}
  {/each}
</svg>
