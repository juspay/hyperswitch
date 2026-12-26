<script>
  export let title;
  export let first = '', second = '', open = false;
</script>
<details class="evidence-row" bind:open>
  <summary><strong>{title}</strong><span>{first}</span><span>{second}</span></summary>
  <div class="row-content"><slot/></div>
</details>

<style>
  .evidence-row{min-width:0;background:var(--surface);margin:0;padding:0;border:0;border-radius:0}
  .evidence-row + :global(.evidence-row){border-top:1px solid var(--border)}
  summary{display:grid;grid-template-columns:10px minmax(0,1fr) minmax(140px,.46fr) minmax(110px,.32fr);align-items:center;gap:12px;min-height:46px;padding:10px 16px}
  summary strong{font-size:13px;color:var(--ink)}
  summary span{color:var(--muted);font-size:12px;font-variant-numeric:tabular-nums}
  summary:hover{background:var(--hover-bg)}
  .row-content{min-width:0;overflow-x:auto;padding:12px 18px 16px 38px}
  @media(max-width:700px){summary{grid-template-columns:10px auto 1fr;gap:2px 10px}summary strong{grid-column:2/-1}
    summary:before{grid-row:1/3}summary span{grid-row:2}.row-content{padding:12px}}
</style>
