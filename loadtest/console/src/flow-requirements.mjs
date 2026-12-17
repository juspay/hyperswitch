// Flows that cannot generate their own payment credentials. Their inputs are
// entered during fixture creation (fixtureInputs in flow-requests.mjs) and
// reused by every load iteration.
export const flowRequirements={
  nt_mit_ntid:{
    connector:'worldpayraft',
    keywords:'nt ntid worldpay raft',
  },
  nt_cit_cryptogram:{
    connector:'worldpayraft',
    keywords:'nt worldpay raft',
  },
};

export const flowRequirement=type=>flowRequirements[type]||null;

/** Lower-case text the flow picker matches a search against. */
export const flowSearchText=(type,label)=>`${label} ${flowRequirement(type)?.keywords||''}`.toLowerCase();

export function flowInputNote(type){
  const requirement=flowRequirement(type);
  return requirement?'Needs network token details, entered during fixture creation.':'';
}

/** Flows in the mix (with traffic) that need entered inputs. */
export function flowsNeedingInputs(flows=[]){
  return [...new Set(flows.filter(flow=>Number(flow.weight)>0&&flowRequirement(flow.scenario)).map(flow=>flow.scenario))];
}

/** Connectors that the selected input flows need but the connector plan does not route to. */
export function missingRequiredConnectors(flows=[],plan){
  const routed=new Set(plan?.mode==='real'?(plan.mix||[]).map(row=>row.connector):[]);
  return [...new Set(flowsNeedingInputs(flows).map(type=>flowRequirement(type).connector))].filter(connector=>!routed.has(connector));
}
