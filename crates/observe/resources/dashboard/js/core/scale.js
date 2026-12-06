// Scales and ticks for the charts.

/** A linear map from a domain to a pixel range. */
export function linear(d0, d1, r0, r1) {
  const span = d1 - d0 || 1;
  const scale = (value) => r0 + ((value - d0) / span) * (r1 - r0);
  scale.invert = (pixel) => d0 + ((pixel - r0) / (r1 - r0 || 1)) * span;
  return scale;
}

/**
 * Round ticks from zero up to a clean number at or above `max`.
 * With `whole`, every tick is a whole number (for counts).
 */
export function niceTicks(max, target = 4, whole = false) {
  if (!(max > 0)) return [0, 1];
  const rough = Math.max(max / target, whole ? 1 : 0);
  const power = 10 ** Math.floor(Math.log10(rough));
  const multiples = whole ? [1, 2, 5, 10] : [1, 2, 2.5, 5, 10];
  const step = multiples.map((m) => m * power).find((candidate) => candidate >= rough * 0.9999999);
  const ticks = [];
  for (let value = 0; value < max + step * 0.999; value += step) ticks.push(Number(value.toPrecision(12)));
  return ticks;
}

const MINUTE = 60_000;
const HOUR = 60 * MINUTE;
const DAY = 24 * HOUR;
const STEPS = [MINUTE, 2 * MINUTE, 5 * MINUTE, 10 * MINUTE, 15 * MINUTE, 30 * MINUTE, HOUR, 2 * HOUR, 3 * HOUR, 6 * HOUR, 12 * HOUR, DAY, 2 * DAY, 7 * DAY];

/** Tick times on clean local-clock boundaries, and the step between them. */
export function timeTicks(from, to, target = 6) {
  const step = STEPS.find((candidate) => (to - from) / candidate <= target) || STEPS[STEPS.length - 1];
  const offset = new Date(from).getTimezoneOffset() * MINUTE;
  const first = Math.ceil((from - offset) / step) * step + offset;
  const ticks = [];
  for (let t = first; t <= to; t += step) ticks.push(t);
  return { ticks, step };
}

const two = (n) => String(n).padStart(2, '0');
const MONTHS = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'];

/** Label a tick: a clock time inside a day, a date at midnight or on day steps. */
export function timeLabel(t, step) {
  const d = new Date(t);
  const midnight = d.getHours() === 0 && d.getMinutes() === 0;
  if (step >= DAY || midnight) return `${MONTHS[d.getMonth()]} ${d.getDate()}`;
  return `${two(d.getHours())}:${two(d.getMinutes())}`;
}

/** Duration ticks (microseconds) from zero to a clean value at or above `max`. */
export function durationTicks(maxUs, target = 3) {
  const ladders = [1, 2, 5, 10, 20, 50, 100, 200, 500, 1000, 2000, 5000, 10_000, 30_000, 60_000, 120_000, 300_000, 600_000].map((ms) => ms * 1000);
  const rough = maxUs / target;
  const step = ladders.find((candidate) => candidate >= rough) || niceTicks(maxUs, target)[1];
  const ticks = [];
  for (let value = 0; value < maxUs + step * 0.999; value += step) ticks.push(value);
  return ticks;
}
