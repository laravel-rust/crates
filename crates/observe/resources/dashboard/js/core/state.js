// Shared state: what the server told us at page load, the time window every
// view reads, and the time under the pointer.

function readConfig() {
  const node = document.getElementById('observe-config');
  try {
    return JSON.parse(node.textContent);
  } catch {
    return {};
  }
}

/**
 * Values the server wrote into the page: base path, application name, environment, version,
 * whether the application records and serves (`standalone`) or only serves (`dashboard`),
 * and whether the dashboard may show other services than the application itself.
 */
export const config = { base: '/observe', app: 'Application', env: '', version: '', mode: 'standalone', others: false, ...readConfig() };

const MINUTE = 60_000;
const HOUR = 60 * MINUTE;
const DAY = 24 * HOUR;

export const PRESETS = [
  { key: '15m', ms: 15 * MINUTE, label: '15 min', words: 'last 15 minutes' },
  { key: '1h', ms: HOUR, label: '1 h', words: 'last hour' },
  { key: '6h', ms: 6 * HOUR, label: '6 h', words: 'last 6 hours' },
  { key: '24h', ms: DAY, label: '24 h', words: 'last 24 hours' },
  { key: '7d', ms: 7 * DAY, label: '7 days', words: 'last 7 days' },
  { key: '30d', ms: 30 * DAY, label: '30 days', words: 'last 30 days' },
];

const REFRESH_MS = 5000;

const range = { preset: '1h', from: null, to: null, live: true };
const rangeListeners = new Set();
const refreshListeners = new Set();

// The service the pages are about. A dashboard that shows several services shows one at a
// time, and the address says which. Without one in the address it is the application's own
// data, or for a dashboard that records nothing the first service there is: the server
// says which that is, and `seen` remembers what it said.
const scope = { service: null };
const serviceListeners = new Set();

/** What the server last said about the services: the one in view and all it shows. */
export const seen = { app: null, services: [] };

/** The longest window an address may ask for. The tape never offers more than a month. */
const LONGEST = 366 * DAY;

/**
 * Take the window from the address: two moments in order that a date can hold, or one of
 * the presets. Anything else in the address means the last hour.
 */
function readUrl() {
  const query = new URLSearchParams(location.search);
  scope.service = (query.get('service') || '').trim() || null;
  const from = Number(query.get('from') || NaN);
  const to = Number(query.get('to') || NaN);
  if (Number.isSafeInteger(from) && Number.isSafeInteger(to) && from > 0 && to > from && to - from <= LONGEST && to < 8.64e15) {
    Object.assign(range, { preset: null, from, to, live: false });
    return;
  }
  const preset = query.get('range');
  Object.assign(range, { preset: PRESETS.some((p) => p.key === preset) ? preset : '1h', from: null, to: null, live: query.get('live') !== '0' });
}

/** The query string that carries the service and the window from one view to the next. */
export function rangeQuery() {
  const query = new URLSearchParams();
  if (scope.service) query.set('service', scope.service);
  if (range.preset) {
    query.set('range', range.preset);
    if (!range.live) query.set('live', '0');
  } else {
    query.set('from', String(range.from));
    query.set('to', String(range.to));
  }
  return query.toString();
}

/** Put the service and the window into the address, in place of whatever the address said about them. */
export function writeUrl() {
  const query = new URLSearchParams(location.search);
  for (const key of ['service', 'range', 'from', 'to', 'live']) query.delete(key);
  for (const [key, value] of new URLSearchParams(rangeQuery())) query.set(key, value);
  history.replaceState(history.state, '', `${location.pathname}?${query}${location.hash}`);
}

function changed() {
  writeUrl();
  for (const listener of rangeListeners) listener(getRange());
}

/**
 * Follow the address after the browser went back or forward: each step in the history
 * shows the window it was left with.
 */
export function syncFromUrl() {
  const before = JSON.stringify(range);
  const service = scope.service;
  readUrl();
  if (scope.service !== service) for (const listener of serviceListeners) listener(scope.service);
  if (JSON.stringify(range) !== before || scope.service !== service) for (const listener of rangeListeners) listener(getRange());
}

/** The service in the address, or null while the server decides which one is shown. */
export function getService() {
  return scope.service;
}

/** The name of the service in view, as far as it is known: for headings and sentences. */
export function serviceName() {
  return scope.service || seen.app || config.app;
}

// What the page in view is called, to name the browser's tab after it and the service.
let pageLabel = null;

/** Name the tab after the page and the service in view. Without a label, the page keeps its name. */
export function nameTab(label) {
  if (label !== undefined) pageLabel = label;
  if (pageLabel !== null) document.title = `${pageLabel} - ${serviceName()} - Observe`;
}

/** Look at another service. Every view loads again, as it does for another window. */
export function setService(name) {
  const next = name || null;
  if (next === scope.service) return;
  scope.service = next;
  for (const listener of serviceListeners) listener(next);
  changed();
}

/**
 * Take the service from the address a link led to: a link to an execution of another
 * service says so itself. An address that names none keeps the service in view.
 */
export function adoptService() {
  const named = (new URLSearchParams(location.search).get('service') || '').trim();
  if (!named || named === scope.service) return;
  scope.service = named;
  for (const listener of serviceListeners) listener(named);
  // What is drawn around the pages follows the window and the service alike.
  for (const listener of rangeListeners) listener(getRange());
}

/**
 * Say in the address which service is in view, when the server chose it: the first there
 * is, for a dashboard with no data of its own. A new service with an earlier name then
 * changes nothing for whoever is looking, or was sent the address.
 */
export function pinService(name) {
  if (!name || scope.service) return;
  scope.service = name;
  writeUrl();
}

/** Called when another service comes into view. */
export function onService(listener) {
  serviceListeners.add(listener);
  return () => serviceListeners.delete(listener);
}

export function getRange() {
  return { ...range };
}

/** Parameters to send with every API call so all views agree on the service and the window. */
export function rangeParams() {
  return { ...serviceParams(), ...(range.preset ? { range: range.preset } : { from: range.from, to: range.to }) };
}

/** The service alone, for a call that is about no window. */
export function serviceParams() {
  return scope.service ? { service: scope.service } : {};
}

/**
 * The window in plain words, for a sentence that goes on "in ...": "the last hour", or
 * "the window from Dec 15, 21:48 to 22:48". Two ends on one day name the day once.
 */
export function rangeWords(format) {
  if (range.preset) return `the ${PRESETS.find((p) => p.key === range.preset).words}`;
  const from = format(range.from);
  const to = format(range.to);
  const day = from.slice(0, from.lastIndexOf(', ') + 2);
  return `the window from ${from} to ${day && to.startsWith(day) ? to.slice(day.length) : to}`;
}

export function setPreset(key) {
  Object.assign(range, { preset: key, from: null, to: null });
  changed();
}

/** Look at a fixed window. Live updates stop, because the window no longer ends at now. */
export function setWindow(from, to) {
  Object.assign(range, { preset: null, from: Math.round(from), to: Math.round(to), live: false });
  changed();
}

export function setLive(live) {
  if (!range.preset) Object.assign(range, { preset: '1h', from: null, to: null });
  range.live = live;
  changed();
}

export function onRange(listener) {
  rangeListeners.add(listener);
  return () => rangeListeners.delete(listener);
}

/** Called every few seconds while the window ends at now and the tab is visible. */
export function onRefresh(listener) {
  refreshListeners.add(listener);
  return () => refreshListeners.delete(listener);
}

setInterval(() => {
  if (!range.live || !range.preset || document.hidden) return;
  for (const listener of refreshListeners) listener();
}, REFRESH_MS);

// The time under the pointer, shared so every chart can mark the same moment.
let cursorTime = null;
const cursorListeners = new Set();

export const cursor = {
  get: () => cursorTime,
  set(time) {
    if (time === cursorTime) return;
    cursorTime = time;
    for (const listener of cursorListeners) listener(time);
  },
  subscribe(listener) {
    cursorListeners.add(listener);
    return () => cursorListeners.delete(listener);
  },
};

// Light and dark. The first paint is handled by theme.js in the document head.
export function toggleTheme() {
  const root = document.documentElement;
  const next = root.dataset.theme === 'dark' ? 'light' : 'dark';
  root.dataset.theme = next;
  try {
    localStorage.setItem('observe-theme', next);
  } catch {
    // Storage can be unavailable; the choice then lasts for this page only (theme.js leaves it be).
    root.dataset.themeKept = 'page';
  }
  return next;
}

readUrl();
