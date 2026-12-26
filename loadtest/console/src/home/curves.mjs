// Shapes for the homepage drawings. They are illustrations, not measurements.
// The scenario and the live run share one load curve, so the plan is recognisable in the result.
const sigmoid = x => 1 / (1 + Math.exp(-x));
const ripple = t => .012 * Math.sin(t * 61) + .009 * Math.sin(t * 97 + 1);

export const fault = {start:.46, end:.6};
export const plannedLoad = t => sigmoid((t - .13) * 34);

const outage = t => sigmoid((t - fault.start - .012) * 150) * (1 - sigmoid((t - fault.end + .012) * 95));
const rebound = t => .09 * Math.exp(-(((t - fault.end - .045) / .022) ** 2));

export const liveLoad = t => .8 * Math.max(.02,
  plannedLoad(t) * (1 - .94 * outage(t) + ripple(t) * (1 - outage(t))) + rebound(t));
export const liveLatency = t => .2 + ripple(t) * 1.6 + .6 * outage(t);
export const liveErrors = t => .05 + .75 * outage(t);

/** Sample fn over 0..end inside a box and join the points with a smooth curve. */
export function curve(fn, {x, y, width, height, end = 1, samples = 90}) {
  const points = Array.from({length:samples + 1}, (_, i) => {
    const t = end * i / samples;
    return [x + width * t, y + height - height * fn(t)];
  });
  const n = value => Number(value.toFixed(1));
  let line = `M${n(points[0][0])} ${n(points[0][1])}`;
  for (let i = 0; i < samples; i++) {
    const before = points[Math.max(0, i - 1)], from = points[i], to = points[i + 1], after = points[Math.min(samples, i + 2)];
    line += `C${n(from[0] + (to[0] - before[0]) / 6)} ${n(from[1] + (to[1] - before[1]) / 6)} ${n(to[0] - (after[0] - from[0]) / 6)} ${n(to[1] - (after[1] - from[1]) / 6)} ${n(to[0])} ${n(to[1])}`;
  }
  const [lastX, lastY] = points[samples];
  return {line, area:`${line}L${n(lastX)} ${y + height}L${x} ${y + height}Z`, last:{x:n(lastX), y:n(lastY)}};
}
