import {formatTestCaseValue} from './result-test-cases.mjs';

// Per-flow values are evidence beside the aggregate check and never change its
// verdict. A flow is flagged only when its own value is past the check's limit.
const count=value=>Number(value).toLocaleString(undefined,{maximumFractionDigits:0});
const latency=id=>/^p(50|95|99)$/.test(id);
// Fewer samples than this make a tail percentile little more than the maximum.
export const minimumTailSamples=100;

function detail(check,flow){
  const notes=[],help=[];
  if(flow.parts&&flow.parts[1]!=null)notes.push(`${count(flow.parts[0])} / ${count(flow.parts[1])}`);
  if(flow.samples!=null){
    notes.push(`n ${count(flow.samples)}`);
    help.push(check.id==='drift'?`${count(flow.samples)} matched samples in each third of steady load`:`${count(flow.samples)} latency samples`);
  }
  if(flow.outageFailures){notes.push(`${count(flow.outageFailures)} failed in outage`);}
  return {detail:notes.join(' · '),detailHelp:help.join(' · ')||null};
}

export function flowBreakdown(check,title=null){
  const flows=check?.byFlow;
  if(!Array.isArray(flows)||flows.length<2)return null;
  const finite=value=>value!=null&&Number.isFinite(value);
  const breaches=value=>check.limit!=null&&finite(value)&&(check.comparison==='≥'?value<check.limit:value>check.limit);
  return {title:title??check.label,
    limitLabel:finite(check.limit)?`${check.comparison} ${formatTestCaseValue({...check,actual:check.limit,lowerBound:false})}`:null,
    rows:flows.map(flow=>({
      name:flow.name,label:flow.label,
      value:formatTestCaseValue({...check,actual:flow.actual,lowerBound:false}),
      ...detail(check,flow),
      lowSample:(latency(check.id)&&check.id!=='p50'&&flow.samples!=null&&flow.samples<minimumTailSamples),
      breach:breaches(flow.actual)
    }))};
}
