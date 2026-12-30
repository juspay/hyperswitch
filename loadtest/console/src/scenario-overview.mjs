import {formatDuration} from './duration.mjs';
import {loadTimeline} from './load-shape.mjs';
import {environmentLabel} from './environments.mjs';
import {faultDisplayName} from './fault-types.mjs';

// The card describes the planned active clock. A failover has no scheduled recovery time.
export function scenarioOverview(profile, targets) {
  return timelineOverview(loadTimeline(profile.load), targets, profile.id);
}

export function timelineOverview(timeline, targets = [], profileId = null) {
  const steps = [];
  const providers = new Set();
  let faults = 0;
  let previousRate;
  let previousKind;
  for (const stage of timeline) {
    const labels = [];
    const kind = stage.from === stage.target ? 'hold' : 'ramp';
    if (kind === 'ramp' || previousRate !== stage.target || previousKind !== kind) {
      labels.push(kind === 'ramp' ? `Ramp to ${stage.target} TPS` : `Hold ${stage.target} TPS`);
    }
    if (stage.fault) {
      faults++;
      const id = stage.fault.target;
      const target = targets.find(item => item.id === id);
      const label = faultDisplayName(target?.label || id);
      const action = stage.fault.action;
      labels.push(action === 'outage'
        ? `${label} outage · ${formatDuration(stage.end - stage.start)}`
        : `${label} ${action}`);
      if (target?.adapter === 'gcp-alloydb' || profileId === 'default:db-failover') providers.add('GCP AlloyDB');
      else if (target?.adapter === 'aws-rds') providers.add('AWS RDS');
      else if (target?.environment && target.environment !== 'unassigned') providers.add(environmentLabel(target.environment));
    }
    if (labels.length) steps.push({at:stage.start, label:labels.join(' · '), fault:Boolean(stage.fault)});
    previousRate = stage.target;
    previousKind = kind;
  }
  if (timeline.length) steps.push({at:timeline.at(-1).end, label:'End load', fault:false});
  return {steps, faults, providers:[...providers]};
}

export function stageClock(seconds) {
  return [Math.floor(seconds / 60), seconds % 60].map(n => String(n).padStart(2,'0')).join(':');
}
