// Formatting. Durations arrive in microseconds, times in Unix milliseconds.

const integer = new Intl.NumberFormat('en-US', { maximumFractionDigits: 0 });

function trim(value, digits) {
  return Number(value.toFixed(digits)).toString();
}

/** 1,284 below ten thousand, then 12.9K, 4.2M, 1.1B. */
export function count(n) {
  if (n === null || n === undefined || Number.isNaN(n)) return '–';
  const abs = Math.abs(n);
  if (abs < 10_000) return integer.format(Math.round(n));
  if (abs < 1_000_000) return `${trim(n / 1_000, abs < 100_000 ? 1 : 0)}K`;
  if (abs < 1_000_000_000) return `${trim(n / 1_000_000, abs < 100_000_000 ? 1 : 0)}M`;
  return `${trim(n / 1_000_000_000, 1)}B`;
}

/** A duration in microseconds as a value and a unit, so the unit can be set smaller. */
export function durationParts(us) {
  if (us === null || us === undefined || Number.isNaN(us)) return ['–', ''];
  const ms = us / 1000;
  if (ms < 1) return [trim(ms, 2), 'ms'];
  if (ms < 10) return [trim(ms, 1), 'ms'];
  if (ms < 1000) return [String(Math.round(ms)), 'ms'];
  const sec = ms / 1000;
  if (sec < 10) return [trim(sec, 2), 's'];
  if (sec < 60) return [trim(sec, 1), 's'];
  const min = sec / 60;
  if (min < 60) return [`${Math.floor(min)} min ${Math.round(sec % 60)}`, 's'];
  return [`${Math.floor(min / 60)} h ${Math.round(min % 60)}`, 'min'];
}

/** "212 ms", "1.24 s", "2 min 5 s". */
export function duration(us) {
  const [value, unit] = durationParts(us);
  return unit ? `${value} ${unit}` : value;
}

/** A share between 0 and 1 as a percentage: "0.8%", "12%", "<0.1%". */
export function percent(share) {
  if (share === null || share === undefined || Number.isNaN(share)) return '–';
  const value = share * 100;
  if (value === 0) return '0%';
  if (value < 0.1) return '<0.1%';
  if (value < 10) return `${trim(value, 1)}%`;
  return `${Math.round(value)}%`;
}

/** Events over a span of time as a rate in the most readable unit. */
export function rate(n, spanMs) {
  if (!spanMs || !n) return '0 per minute';
  const perSecond = n / (spanMs / 1000);
  if (perSecond >= 1) return `${trim(perSecond, perSecond < 10 ? 1 : 0)} per second`;
  const perMinute = perSecond * 60;
  if (perMinute >= 1) return `${trim(perMinute, perMinute < 10 ? 1 : 0)} per minute`;
  return `${trim(perMinute * 60, 1)} per hour`;
}

export function bytes(n) {
  if (n === null || n === undefined) return '–';
  if (n < 1024) return `${n} B`;
  if (n < 1024 ** 2) return `${trim(n / 1024, 1)} KB`;
  if (n < 1024 ** 3) return `${trim(n / 1024 ** 2, 1)} MB`;
  return `${trim(n / 1024 ** 3, 2)} GB`;
}

const two = (n) => String(n).padStart(2, '0');
const MONTHS = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'];

/** "14:05", or "14:05:09" with seconds. Local time. */
export function clock(ms, seconds = false) {
  const d = new Date(ms);
  return `${two(d.getHours())}:${two(d.getMinutes())}${seconds ? `:${two(d.getSeconds())}` : ''}`;
}

/** "14:05:09.482" for lines inside one execution. */
export function clockMillis(ms) {
  const d = new Date(ms);
  return `${clock(ms, true)}.${String(d.getMilliseconds()).padStart(3, '0')}`;
}

/** "Dec 6". */
export function day(ms) {
  const d = new Date(ms);
  return `${MONTHS[d.getMonth()]} ${d.getDate()}`;
}

/** "Dec 6, 14:05". */
export function dayTime(ms, seconds = false) {
  return `${day(ms)}, ${clock(ms, seconds)}`;
}

/** "just now", "3 min ago", "2 h ago", "5 days ago", then the date. */
export function ago(ms, now = Date.now()) {
  const sec = Math.max(0, (now - ms) / 1000);
  if (sec < 10) return 'just now';
  if (sec < 60) return `${Math.floor(sec)} s ago`;
  if (sec < 3600) return `${Math.floor(sec / 60)} min ago`;
  if (sec < 86_400) return `${Math.floor(sec / 3600)} h ago`;
  if (sec < 86_400 * 14) return `${Math.floor(sec / 86_400)} days ago`;
  return day(ms);
}

/** A span of time in words: "15 minutes", "1 hour", "7 days". */
export function span(ms) {
  const minutes = Math.round(ms / 60_000);
  if (minutes < 60) return `${minutes} minute${minutes === 1 ? '' : 's'}`;
  const hours = Math.round(minutes / 60);
  if (hours < 48) return `${hours} hour${hours === 1 ? '' : 's'}`;
  const days = Math.round(hours / 24);
  return `${days} days`;
}

/** How a figure moved against the period before: a signed percentage and a direction. */
export function change(now, before) {
  if (before === null || before === undefined || before === 0 || now === null || now === undefined) return null;
  const delta = (now - before) / before;
  if (Math.abs(delta) < 0.005) return { text: 'no change', direction: 0 };
  const magnitude = Math.abs(delta) >= 10 ? `${Math.round(Math.abs(delta))}×` : percent(Math.abs(delta));
  return { text: `${magnitude} ${delta > 0 ? 'more' : 'less'}`, direction: Math.sign(delta), delta };
}

/** Plural helper: plural(3, 'request') is "3 requests". */
export function plural(n, one, many = `${one}s`) {
  return `${count(n)} ${n === 1 ? one : many}`;
}
