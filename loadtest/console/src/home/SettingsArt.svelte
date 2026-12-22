<script>
const sections=['Environment','Connections','Database & TLS','Results limits','Grafana'];
const services=['Router','PM service','Superposition','DB'];
</script>
<svg viewBox="0 0 560 300" role="img" aria-label="Settings sections, with Connections open and the Router, PM service, Superposition and database connected">
  <rect x=".5" y="4.5" width="559" height="291" rx="12" fill="#fff" stroke="#dbe2ec"/><path d="M186 24V276" stroke="#eef2f7"/>
  {#each sections as section,i}
    {@const y=52+i*44}
    {#if i===1}<rect x="18" y={y-19} width="152" height="34" rx="8" fill="#edf4ff"/>{/if}
    <text class:active={i===1} x="32" y={y+3}>{section}</text>
  {/each}
  <text class="strong" x="210" y="46">Connections</text>
  {#each services as service,i}
    {@const y=92+i*46}
    <text x="210" y={y+4}>{service}</text>
    <rect x="322" y={y-13} width="170" height="28" rx="7" fill="#f7f9fc" stroke="#dbe2ec"/><rect x="334" y={y-2} width={[96,112,84,104][i]} height="5" rx="2.5" fill="#cbd4e1"/>
    <circle cx="520" cy={y} r="9" fill="#eef9f2" stroke="#b9d9c7"/><path d={`M516.5 ${y+.2}l2.6 2.6 4.6-5.2`} fill="none" stroke="#24764d" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"/>
  {/each}
</svg>
<style>svg text.active{font-weight:600;fill:var(--accent)}</style>
