<script>
const checks=[{label:'Server-side p99',value:.5},{label:'HTTP errors',value:.16},{label:'Latency change',value:.34},{label:'Recovery time',value:.62}];
// A failed payment still reconciles when both sides agree on it.
const outcomes=['succeeded','succeeded','failed','succeeded'];
const counts=[[308,'1,200','Matched'],[385,'0','Missing'],[456,'0','Mismatched']];
</script>
<svg viewBox="0 0 560 330" role="img" aria-label="Checks measured against their limits, and recorded payment statuses reconciled with the database">
  <rect x=".5" y="4.5" width="559" height="321" rx="12" fill="#fff" stroke="#dbe2ec"/><path d="M284 24V306" stroke="#eef2f7"/>
  <text class="strong" x="26" y="42">Checks</text><text class="small" x="208" y="84" text-anchor="middle">Limit</text>
  {#each checks as {label,value},i}
    {@const y=84+i*56}
    <text x="26" {y}>{label}</text>
    <g stroke-width="5" stroke-linecap="round"><path d={`M28 ${y+17}H246`} stroke="#edf1f6"/><path d={`M28 ${y+17}H${28+218*value}`} stroke="#7dbb98"/></g><path d={`M208 ${y+9}v16`} stroke="#8a97a8" stroke-width="1.2" stroke-linecap="round"/>
  {/each}
  <text class="strong" x="308" y="42">Reconciliation</text><text class="small" x="308" y="70">Client</text><text class="small" x="450" y="70">Database</text>
  {#each outcomes as outcome,i}
    {@const y=98+i*38}
    <rect x="308" y={y-15} width="84" height="28" rx="7" fill="#f3f8ff" stroke="#c9defa"/><text class="outcome" x="350" y={y+3.5} text-anchor="middle">{outcome}</text>
    <rect x="450" y={y-15} width="84" height="28" rx="7" fill="#f7f9fc" stroke="#dbe2ec"/><text class="outcome" x="492" y={y+3.5} text-anchor="middle">{outcome}</text>
    <path d={`M396 ${y-1}H446`} stroke="#b9d9c7" stroke-width="1.2"/><circle cx="421" cy={y-1} r="8" fill="#eef9f2" stroke="#b9d9c7"/><path d={`M417.8 ${y-.8}l2.3 2.3 4-4.6`} fill="none" stroke="#24764d" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round"/>
  {/each}
  <path d="M308 252H534" stroke="#eef2f7"/>
  {#each counts as [x,count,label]}<text class="count" {x} y="284">{count}</text><text class="small" {x} y="303">{label}</text>{/each}
</svg>
<style>svg text.outcome{font-size:12px;fill:#46556b}svg text.count{font-size:20px;font-weight:600;letter-spacing:-.02em;fill:var(--ink)}</style>
