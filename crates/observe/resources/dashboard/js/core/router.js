// Client-side routing over the History API, and the loop every page uses to
// load its data again when the window changes.

import { h, fill } from './dom.js';
import { config, onRange, onRefresh, rangeQuery } from './state.js';

const routes = [];
let outlet = null;
let active = null;
let onNavigate = () => {};

function compile(pattern) {
  const names = [];
  const source = pattern.replace(/:[a-z]+/g, (name) => {
    names.push(name.slice(1));
    return '([^/]+)';
  });
  return { regex: new RegExp(`^${source}/?$`), names };
}

/** Register a page: `route('/requests/:id', page)`. */
export function route(pattern, page) {
  routes.push({ ...compile(pattern), page, pattern });
}

/** A link inside the dashboard that keeps the current time window. */
export function href(path, extra = {}) {
  const query = new URLSearchParams(rangeQuery());
  for (const [key, value] of Object.entries(extra)) if (value !== null && value !== undefined && value !== '') query.set(key, String(value));
  return `${config.base}${path === '/' ? '' : path}?${query}`;
}

function currentPath() {
  const path = location.pathname.startsWith(config.base) ? location.pathname.slice(config.base.length) : '/';
  return path === '' ? '/' : path;
}

function render() {
  const path = currentPath();
  if (active && active.destroy) active.destroy();
  active = null;
  fill(outlet);
  outlet.removeAttribute('aria-busy');
  for (const candidate of routes) {
    const match = candidate.regex.exec(path);
    if (!match) continue;
    const params = Object.fromEntries(candidate.names.map((name, i) => [name, decodeURIComponent(match[i + 1])]));
    onNavigate(path);
    active = candidate.page({ outlet, params, query: new URLSearchParams(location.search), path }) || null;
    return;
  }
  onNavigate(path);
  fill(
    outlet,
    h('div.notice', h('h2', 'This page does not exist'), h('p', 'The address may be out of date. Start again from the overview.'), h('a.btn', { href: href('/') }, 'Open the overview')),
  );
}

export function navigate(target, { replace = false } = {}) {
  if (replace) history.replaceState(null, '', target);
  else history.pushState(null, '', target);
  render();
  window.scrollTo(0, 0);
}

/** Start routing into `element`. `navigated(path)` runs on every page change. */
export function start(element, navigated) {
  outlet = element;
  onNavigate = navigated;
  window.addEventListener('popstate', render);
  document.addEventListener('click', (event) => {
    if (event.defaultPrevented || event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
    const link = event.target.closest('a[href]');
    if (!link || link.target || link.origin !== location.origin) return;
    if (link.pathname !== config.base && !link.pathname.startsWith(`${config.base}/`)) return;
    if (link.pathname.startsWith(`${config.base}/assets/`) || link.pathname.startsWith(`${config.base}/api/`)) return;
    event.preventDefault();
    navigate(link.pathname + link.search);
  });
  render();
}

function failure(error, retry) {
  const denied = error.status === 401 || error.status === 403;
  return h(
    'div.notice',
    { role: 'alert' },
    h('h2', denied ? 'You do not have access to this dashboard' : 'This view could not be loaded'),
    h('p', denied ? 'Sign in with an account that is allowed to open it, then reload the page.' : error.message || 'The request did not complete.'),
    denied ? null : h('button.btn', { type: 'button', onclick: retry }, 'Try again'),
  );
}

/**
 * Load data and draw it, now and again whenever the time window changes or the
 * live refresh ticks. While reloading, the previous render stays in place,
 * dimmed, so the layout never jumps. Returns a function that stops the loop.
 */
export function live(element, load, draw) {
  let controller = null;
  let stopped = false;
  let drawn = false;

  async function run(quiet) {
    if (controller) controller.abort();
    controller = new AbortController();
    const mine = controller;
    if (!quiet) element.setAttribute('aria-busy', 'true');
    try {
      const data = await load(mine.signal);
      if (stopped || mine.signal.aborted) return;
      draw(data);
      drawn = true;
    } catch (error) {
      if (stopped || error.name === 'AbortError') return;
      if (!quiet || !drawn) fill(element, failure(error, () => run(false)));
    } finally {
      if (!mine.signal.aborted) element.removeAttribute('aria-busy');
    }
  }

  const offRange = onRange(() => run(false));
  const offRefresh = onRefresh(() => run(true));
  run(false);

  return () => {
    stopped = true;
    if (controller) controller.abort();
    offRange();
    offRefresh();
  };
}
