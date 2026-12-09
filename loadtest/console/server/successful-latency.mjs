import {DatabaseSync} from 'node:sqlite';
import path from 'node:path';
import {faultWindows} from './display-errors.mjs';
export const successfulConfirmWhere="operation='payment_confirm' AND role='measured' AND api_status_code>=200 AND api_status_code<300 AND status IN ('succeeded','requires_capture','processing') AND server_latency_ms IS NOT NULL AND server_latency_ms>=0";
function sortedPercentile(values,percentile){
 if(!values.length)return null;
 const index=(values.length-1)*percentile,low=Math.floor(index),high=Math.ceil(index);
 return values[low]+(values[high]-values[low])*(index-low);
}
export function latencyPercentile(values,percentile){return sortedPercentile(values.sort((a,b)=>a-b),percentile);}
/** Summarize individual request latencies, preserving genuine tails and excluding only invalid measurements. */
export function latencyStatistics(values){
 const sorted=values.filter(v=>Number.isFinite(v)&&v>=0).sort((a,b)=>a-b),count=sorted.length;
 return {count,min:sorted[0]??null,max:sorted.at(-1)??null,mean:count?sorted.reduce((sum,v)=>sum+v,0)/count:null,median:sortedPercentile(sorted,.5),p99:sortedPercentile(sorted,.99)};
}
export const latencyP99=values=>latencyPercentile(values,.99);
export function mergeLatencyWindows(windows){
 const merged=[];
 for(const window of [...windows].sort((a,b)=>a.from-b.from)){
  const previous=merged.at(-1);
  if(previous&&previous.to>=window.from&&previous.stageIndex===window.stageIndex)previous.to=Math.max(previous.to,window.to);
  else merged.push({...window});
 }
 return merged;
}
// Select by recorded state boundaries, never by the magnitude of a latency.
export function settledLatencyWindows({normalWindows,faults,startedAt,end,settlingSeconds}){
 const settling=settlingSeconds*1000,activeFaults=faults.filter(f=>!f.skipped);
 const clip=(from,to)=>mergeLatencyWindows(normalWindows.flatMap(w=>{
  const a=Math.max(from,w.from),b=Math.min(to,w.to);return b>a?[{from:a,to:b}]:[];
 }));
 const normal=clip(startedAt+settling,Math.min(end,activeFaults[0]?.from??end));
 const outage=[],recovery=[];
 for(const fault of activeFaults){
  const onset=fault.unavailableAt??fault.startedAt;
  const until=Math.min(fault.restoreAt??end,fault.recoveredAt??end,end);
  if(onset!=null&&until>onset+settling)outage.push({from:onset+settling,to:until,stageIndex:fault.stageIndex});
  if(fault.recoveredAt!=null){
   const next=activeFaults.find(f=>f.from>fault.recoveredAt);
   recovery.push(...clip(fault.recoveredAt+settling,Math.min(next?.from??end,end)).map(w=>({...w,stageIndex:fault.stageIndex})));
  }
 }
 return {normal,outage,recovery};
}
export function containedLatencySample(row,windows){
 const end=row.observed_at,start=row.flow_started_at??end-Math.max(0,row.latency_ms||0);
 return windows.some(w=>start>=w.from&&end>=start&&end<w.to);
}
export function latencyPhase(row,windows,recoverySeconds=10){
 const end=row.observed_at,start=end-(row.latency_ms||0),outages=[...windows.vault,...windows.database];
 const overlap=([from,to])=>start<to&&end>=from;
 if(outages.some(overlap))return 'outage';
 if(outages.filter(([,to])=>Number.isFinite(to)).map(([,to])=>[to,to+recoverySeconds*1000]).some(overlap))return 'recovery';
 return 'normal';
}
const cache=new Map();
export function successfulServerLatency(directory,recording,events=[],config={}){
 // The recorder may create the database after the caller looked for its run.
 if(!recording?.run_id)return null;
 const windows=faultWindows(events,config),recoverySeconds=10;
 const key=recording?.ended_at?`${directory}:${recording.run_id}:${recording.persisted}:${recording.ended_at}:${JSON.stringify(windows)}`:null;
 if(key&&cache.has(key))return cache.get(key);
 let db;
 try{
  db=new DatabaseSync(path.join(directory,'results.sqlite'),{readOnly:true});
  if(!db.prepare('PRAGMA table_info(request_events)').all().some(c=>c.name==='server_latency_ms'))return null;
  const all=[],flows={},phases={normal:[],outage:[],recovery:[]};
  for(const row of db.prepare(`SELECT flow_id,server_latency_ms,observed_at,latency_ms FROM request_events WHERE run_id=? AND ${successfulConfirmWhere}`).iterate(recording.run_id)){
   if(!Number.isFinite(row.server_latency_ms))continue;
   all.push(row.server_latency_ms);const name=String(row.flow_id).split(':').at(-3);(flows[name]??=[]).push(row.server_latency_ms);
   phases[latencyPhase(row,windows,recoverySeconds)].push(row.server_latency_ms);
  }
  const result={p99:latencyP99(all),flows:Object.fromEntries(Object.entries(flows).map(([name,values])=>[name,latencyP99(values)])),recoverySeconds,
   phases:Object.entries(phases).map(([state,values])=>({state,count:values.length,p50:latencyPercentile(values,.5),p95:latencyPercentile(values,.95),p99:latencyP99(values)}))};
  if(key){cache.set(key,result);if(cache.size>8)cache.delete(cache.keys().next().value);}
  return result;
 }catch(error){if(error.code==='ERR_SQLITE_ERROR')return null;throw error;}finally{db?.close();}
}
