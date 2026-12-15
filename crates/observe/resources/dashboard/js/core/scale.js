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

/**
 * Round ticks for an amount of memory: clean numbers of the unit it is written in, which
 * counts in 1024s. Ticks that are round in bytes read "95.4 MB, 190.7 MB".
 */
export function byteTicks(max, target = 3) {
  if (!(max > 0)) return [0, 1024];
  const unit = byteUnit(max);
  return niceTicks(max / unit, target, unit === 1).map((value) => value * unit);
}

/** The unit an amount of memory is written in: the bytes of a KB, an MB or a GB. */
export function byteUnit(max) {
  return [1024 ** 3, 1024 ** 2, 1024].find((size) => max >= size) || 1;
}

const MINUTE = 60_000;
const HOUR = 60 * MINUTE;
const DAY = 24 * HOUR;
const STEPS = [MINUTE, 2 * MINUTE, 5 * MINUTE, 10 * MINUTE, 15 * MINUTE, 30 * MINUTE, HOUR, 2 * HOUR, 3 * HOUR, 6 * HOUR, 12 * HOUR, DAY, 2 * DAY, 7 * DAY];

/** Tick times on clean local-clock boundaries, and the step between them. */
export function timeTicks(from, to, target = 6) {
  const ticks = [];
  if (!Number.isFinite(from) || !Number.isFinite(to) || to <= from) return { ticks, step: STEPS[STEPS.length - 1] };
  // Past the listed steps, whole weeks: as many as keep the number of ticks within the target.
  const step = STEPS.find((candidate) => (to - from) / candidate <= target) || Math.ceil((to - from) / (7 * DAY) / target) * 7 * DAY;
  const start = new Date(from);

  if (step >= DAY) {
    // Count days on the local calendar, so every tick is a local midnight, also in a
    // window in which the clocks change.
    const every = step / DAY;
    let index = Math.ceil(Math.floor(Date.UTC(start.getFullYear(), start.getMonth(), start.getDate()) / DAY) / every) * every;
    for (let guard = 0; guard < 400; guard += 1, index += every) {
      const day = new Date(index * DAY);
      const t = new Date(day.getUTCFullYear(), day.getUTCMonth(), day.getUTCDate()).getTime();
      if (t > to) break;
      if (t >= from) ticks.push(t);
    }
  } else if (step >= HOUR) {
    // Whole hours are read off the local clock for the same reason.
    const every = step / HOUR;
    const hour = Math.floor(start.getHours() / every) * every;
    for (let k = 0; k < 400; k += 1) {
      const t = new Date(start.getFullYear(), start.getMonth(), start.getDate(), hour + k * every).getTime();
      if (t > to) break;
      if (t >= from && (!ticks.length || t > ticks[ticks.length - 1])) ticks.push(t);
    }
  } else {
    const offset = start.getTimezoneOffset() * MINUTE;
    const first = Math.ceil((from - offset) / step) * step + offset;
    for (let t = first; t <= to && ticks.length < 400; t += step) ticks.push(t);
  }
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
  if (!(maxUs > 0) || !Number.isFinite(maxUs)) return [0, ladders[0]];
  const rough = maxUs / target;
  const step = ladders.find((candidate) => candidate >= rough) || niceTicks(maxUs, target)[1];
  // The last tick is at or above the largest value, so nothing is drawn above the axis.
  const ticks = [0];
  while (ticks[ticks.length - 1] < maxUs && ticks.length < 12) ticks.push(ticks.length * step);
  return ticks;
}
