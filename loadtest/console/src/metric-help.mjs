import {formatTestCaseLimit} from './result-test-cases.mjs';

// One source for Results tooltips. Each text says what is measured, over which
// window, and (from the run's saved limits) when it passes.

export const familyHelp={
  'Steady-load performance':'Is the system stable at the offered rate with no fault running? Measured over the hold stages only; fault and recovery windows are excluded.',
  'Database failover':'The primary PostgreSQL instance is forced to fail over while load runs. Judges how long the database is unavailable, whether payment traffic resumes without restarts, and that no acknowledged payment is lost.',
  'Cache failover':'Redis fails over while load runs. Judges how long it is unavailable and that no acknowledged payment is lost.',
  'Card vault interruption':'Card vault pods are stopped while load runs. Flows that need the vault are expected to fail during the outage; judges how quickly the vault serves requests again.',
  'Payment confirmations':'Share of payment confirmations that succeeded, outside any outage.',
  'Flow completion':'Share of started flows that completed.'
};

export const testCaseHelp={
  completion:'Share of payment confirmations that succeeded. Confirmations attempted during an outage are excluded and listed separately.',
  'TC-01':'Records API calls per payment at a low rate, to size later tests.',
  'TC-02':'Holds the offered rate and checks throughput, HTTP errors, server-side p99 and whether latency changed between the start and end of the hold stages.',
  'TC-03':'Steps up to a burst rate and holds it; checks throughput and latency during the burst.',
  'TC-04':'Forces a PostgreSQL failover. Passes when the database is available again within the limit.',
  'TC-05':'After the database failover, passes when at least one payment confirmation succeeds: proof the router reconnected without a restart.',
  'TC-06':'Fails Redis over. Passes when it is available again within the limit.',
  'TC-07':'Loss of one cluster zone while load runs.',
  'TC-08':'Loss of a cluster zone and the database zone together.',
  'TC-09':'Load spread across several merchants; checks that every configured merchant received traffic.',
  'TC-10':'Stops the card vault pods. Passes when the vault serves requests again within the limit.',
  'observations-ramp':'Ramp periods not assigned to a test case. Recorded for reference.',
  'observations-fault':'Fault periods whose target has no matching test case. Recorded for reference.'
};

const settling=s=>`${s??10}s`;
const percentileText=(p,s)=>`${p}% of successful payment confirmations finished within this time. Measures Hyperswitch overhead: the router's x-hs-latency, its own processing time without the connector call, network or client time. Settled periods only: outages, the first ${settling(s)} after a state change, and flows that span a change are excluded.`;

const checkHelp={
  throughput:({recovery,s})=>recovery
    ?`Successful flows in the first ${settling(s)} after recovery ÷ what the offered rate completes in ${settling(s)}. Over 100% is normal: work queued during the outage completes then.`
    :'Successful flows in the window ÷ flows the offered rate should have completed. Dropped or slow flows count against it.',
  tps:()=>'Payment flows that completed successfully per second in this window.',
  errors:({fault})=>`Payment create and confirm requests that returned a non-2xx status or no response, as a share of all of them.${fault?' Recorded only during a fault.':''}`,
  failed:()=>'Every measured request, at any step, that failed during the outage window. Expected impact; recorded only.',
  'failed-creation':()=>'Part of the total above: payment create calls that failed during the outage. Expected impact; reconciliation lists them as "creation unverified".',
  'failed-other':()=>'Part of the total above: requests that failed at any other step during the outage, such as customer creation or confirmation.',
  'total-failed':()=>'Every request that failed during the outage windows of this test case, at any step. The rows below split it by the step that failed. Recorded only.',
  completed:()=>'Flows that ended inside this window with a successful payment confirmation.',
  p50:({recovery,s})=>percentileText(50,s)+(recovery?recoveryLatencyNote(s):''),
  p95:({recovery,s})=>percentileText(95,s)+(recovery?recoveryLatencyNote(s):''),
  p99:({recovery,s})=>percentileText(99,s)+(recovery?recoveryLatencyNote(s):''),
  drift:()=>'Did payments get slower as the test went on? This compares the typical server-side latency at the start of steady load with the end (the first third against the last third), flow by flow, and shows the flow that changed most. 0% means the same speed throughout. A rising figure points to gradual slowdown, such as a memory leak or a connection pool filling up.',
  recovery:({check})=>/database/i.test(check.label||'')
    ?'From the first failed SQL probe to the final successful one. A brief success followed by another failure does not end the outage.'
    :'From the start of restoration until the target reports it is restored.',
  'outage-recovered':()=>'Of the payments that started while the service was out, the share that still succeeded once it came back. The rest failed. Recorded only.',
  'application-reconnection':()=>'Of the payments that started while the database was out, the share that still succeeded once it came back; the rest failed. Separately, at least one successful confirmation after recovery proves the router re-established its database connections without a restart.',
  lost:()=>'Payments the router acknowledged with a 2xx that are missing from the database after reconciliation. Shows "—" until reconciliation has run.',
  completion:()=>'Share of payment confirmations that succeeded, including those still in flight when load ended. Confirmations attempted during an outage are excluded and counted separately.',
  'calls-per-payment':()=>'API calls made per completed payment. Not yet recorded.',
  'merchant-coverage':()=>'Whether every configured merchant received measured traffic. Not yet verified.'
};
const recoveryLatencyNote=s=>` After recovery covers the settled period from ${settling(s)} after recovery until the next fault or the end of load.`;

/** Tooltip text for a check row or card metric. */
export function metricHelp(check,{settlingSeconds=null}={}){
  if(!check)return null;
  if(check.id.startsWith('failed-step:'))return 'Part of the total above: requests that failed at this step during the outage. A flow stops at its first failed step, so later steps are never sent.';
  const text=checkHelp[check.id]?.({check,s:settlingSeconds,recovery:String(check.source||'').startsWith('recovery-'),fault:String(check.source||'').startsWith('fault-')});
  if(!text)return null;
  const rule=check.limit!=null&&check.outcome!=='recorded'?` Pass when ${formatTestCaseLimit(check)}.`:'';
  return text+rule;
}

export const periodHelp={
  fault:'From the fault starting until the target recovered.',
  recovery:s=>`The first ${settling(s)} after recovery.`
};

export const latencyStateHelp={
  normal:s=>`Load before the first fault, skipping the first ${settling(s)} of load. Load after a fault is reported under After recovery.`,
  outage:s=>`Inside an outage, from ${settling(s)} after the target became unavailable until restoration began or it recovered.`,
  recovery:s=>`From ${settling(s)} after recovery until the next fault or the end of load.`
};

export const latencyPathHelp={
  hs:"Hyperswitch overhead: the router's own processing time for the confirmation (x-hs-latency), excluding the connector call, network and client time.",
  full:'Full confirmation time as the load generator saw it: Hyperswitch overhead plus the connector call and network.'
};
