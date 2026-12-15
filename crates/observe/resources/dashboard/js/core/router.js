// Client-side routing over the History API, and the loop every page uses to
// load its data again when the window changes.

import { h, fill } from './dom.js';
import { adoptService, config, nameTab, onRange, onRefresh, rangeQuery, setService, syncFromUrl, writeUrl } from './state.js';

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

/**
 * Keep a page's own choices (its order, its filters) in the address, so that a reload or
 * the way back brings the page up as it was left. A choice at its default is left out.
 */
export function remember(choices) {
  const query = new URLSearchParams(location.search);
  for (const [key, value] of Object.entries(choices)) {
    if (value === null || value === undefined || value === '') query.delete(key);
    else query.set(key, String(value));
  }
  const text = query.toString();
  const target = `${location.pathname}${text ? `?${text}` : ''}${location.hash}`;
  if (target !== `${location.pathname}${location.search}${location.hash}`) history.replaceState(history.state, '', target);
}

// How far down the reader was on each page of the history. A browser puts a reader back
// before the page has its data, when there is nothing yet to scroll to: this does it after.
let wanted = null;
let wantedUntil = 0;
let saveTimer = null;

function saveScroll() {
  clearTimeout(saveTimer);
  if (wanted !== null) return;
  const at = Math.round(window.scrollY);
  if ((history.state && history.state.scroll) !== at) history.replaceState({ ...history.state, scroll: at }, '');
}

/** Take up the place this page of the history was left at; it is returned to once the page is tall enough. */
function recallScroll() {
  const at = history.state && history.state.scroll;
  wanted = at > 0 ? at : null;
  wantedUntil = Date.now() + 5000;
}

function placeReader() {
  if (wanted === null) return;
  if (Date.now() > wantedUntil) {
    wanted = null;
    return;
  }
  window.scrollTo(0, wanted);
  if (Math.abs(window.scrollY - wanted) < 2) wanted = null;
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
  wanted = null;
  saveScroll();
  if (replace) history.replaceState(null, '', target);
  else history.pushState(null, '', target);
  // A link to something another service ran says which service: that one comes into view.
  adoptService();
  // A link may have been drawn before the window last changed: the window in view stays.
  writeUrl();
  render();
  window.scrollTo(0, 0);
}

/** Start routing into `element`. `navigated(path)` runs on every page change. */
export function start(element, navigated) {
  outlet = element;
  onNavigate = navigated;
  if ('scrollRestoration' in history) history.scrollRestoration = 'manual';
  window.addEventListener('popstate', () => {
    recallScroll();
    syncFromUrl();
    render();
  });
  window.addEventListener('scroll', () => {
    clearTimeout(saveTimer);
    saveTimer = setTimeout(saveScroll, 150);
  }, { passive: true });
  // A reader who moves on their own is not pulled back.
  for (const type of ['wheel', 'touchstart', 'keydown', 'pointerdown']) window.addEventListener(type, () => { wanted = null; }, { passive: true, capture: true });
  // A reload comes back to the same place too.
  recallScroll();
  document.addEventListener('click', (event) => {
    if (event.defaultPrevented || event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
    const link = event.target.closest('a[href]');
    if (!link) return;
    // A link inside a drawing keeps its address and its target as objects, not as text.
    const drawn = typeof link.href !== 'string';
    const target = drawn ? link.target.baseVal : link.target;
    const to = new URL(drawn ? link.href.baseVal : link.href, location.href);
    if (target || to.origin !== location.origin) return;
    if (to.pathname !== config.base && !to.pathname.startsWith(`${config.base}/`)) return;
    if (to.pathname.startsWith(`${config.base}/assets/`) || to.pathname.startsWith(`${config.base}/api/`)) return;
    // Signing in and out are pages the server draws.
    if (to.pathname === `${config.base}/login` || to.pathname === `${config.base}/logout`) return;
    event.preventDefault();
    navigate(to.pathname + to.search);
  });
  render();
}

/** A page that could not load never learned its name: its heading says so instead of "Loading". */
function untitled(word) {
  const heading = document.querySelector('.topbar h1');
  if (!heading || heading.textContent !== 'Loading') return;
  heading.textContent = word;
  nameTab(word);
}

function failure(error, retry) {
  const denied = error.status === 401 || error.status === 403;
  const code = error.body && error.body.code;
  if (code === 'no-service') {
    // A dashboard that only serves has nothing of its own to show: it waits for a service.
    untitled('Waiting');
    return h(
      'div.notice',
      { role: 'status' },
      h('h2', 'No service has recorded anything yet'),
      h('p', 'This dashboard shows what other applications record. Start one with ', h('code', 'OBSERVE_MODE=record'), ' and the same database as this dashboard, and it appears here a few seconds after its first request.'),
      h('button.btn', { type: 'button', onclick: retry }, 'Look again'),
    );
  }
  if (code === 'unknown-service') {
    untitled('Not shown');
    return h(
      'div.notice',
      { role: 'alert' },
      h('h2', 'This dashboard does not show that service'),
      h('p', 'The address names a service this dashboard was not told to show, or one that has recorded nothing. The services it shows are in the list at the top of the navigation.'),
      h('button.btn', { type: 'button', onclick: () => setService(null) }, 'Show a service it has'),
    );
  }
  if (error.status === 404) {
    // Trying again cannot bring back what is no longer kept.
    untitled('Not found');
    return h('div.notice', { role: 'alert' }, h('h2', 'Nothing is kept under this address'), h('p', error.message || 'It may be older than what is kept.'), h('a.btn', { href: href('/') }, 'Open the overview'));
  }
  untitled(denied ? 'No access' : 'Not loaded');
  if (denied) {
    // With an access token the way back in is the sign-in form; otherwise it is the application's own sign-in.
    return h(
      'div.notice',
      { role: 'alert' },
      h('h2', 'You do not have access to this dashboard'),
      h('p', config.token ? 'Your sign-in may have ended. Sign in again to carry on.' : 'Sign in to the application with an account that is allowed to open it, then reload this page.'),
      config.token ? h('a.btn', { href: `${config.base}/login` }, 'Sign in') : null,
    );
  }
  return h(
    'div.notice',
    { role: 'alert' },
    h('h2', 'This view could not be loaded'),
    h('p', error.status ? error.message : 'The server did not answer. It may be restarting, or the connection may be down.'),
    h('button.btn', { type: 'button', onclick: retry }, 'Try again'),
  );
}

/** Where the focus is inside `root`, as child positions, so it can be found again after a redraw. */
function focusPath(root) {
  const active = document.activeElement;
  if (!active || active === root || !root.contains(active)) return null;
  const path = [];
  for (let node = active; node !== root; node = node.parentElement) path.unshift([...node.parentElement.children].indexOf(node));
  return { path, tag: active.tagName };
}

/** Put the focus back where it was when a redraw replaced the element that held it. */
function restoreFocus(root, held) {
  if (!held || root.contains(document.activeElement)) return;
  let node = root;
  for (const index of held.path) {
    node = node.children[index];
    if (!node) return;
  }
  if (node.tagName === held.tag) node.focus({ preventScroll: true });
}

/**
 * Load data and draw it, now and again whenever the time window changes or the
 * live refresh ticks. While reloading, the previous render stays in place,
 * dimmed, so the layout never jumps. Returns a function that stops the loop;
 * its `reload()` loads again at once.
 *
 * When a load fails, what `draw` built is kept, never thrown away: a later load
 * that works draws into it again. If nothing was drawn yet, or the reader may no
 * longer see it, a notice takes its place meanwhile. If something was drawn, it
 * stays on screen under a line that says it is no longer being updated.
 */
/** The loads that last failed. Asking one to try again asks them all: they failed together. */
const failed = new Set();

export function live(element, load, draw) {
  let controller = null;
  let stopped = false;
  let drawn = false;
  // Until the first figures are in, the frame they go into is kept out of sight (see .is-loading).
  element.classList.add('is-loading');
  let loadedAt = null;
  let notice = null;
  let stale = null;
  let waiting = null;
  let waitTimer = null;

  const clear = () => {
    if (notice) notice.remove();
    if (stale) stale.remove();
    notice = null;
    stale = null;
    element.classList.remove('is-failed');
  };
  const settle = () => {
    clearTimeout(waitTimer);
    if (waiting) waiting.remove();
    waiting = null;
  };
  const again = () => run(false);
  const retryAll = () => {
    for (const retry of [...failed]) retry();
  };

  async function run(quiet) {
    if (controller) controller.abort();
    controller = new AbortController();
    const mine = controller;
    if (!quiet) {
      element.setAttribute('aria-busy', 'true');
      // A first load that takes a while says so, instead of showing empty frames.
      settle();
      if (!drawn && !notice) {
        waitTimer = setTimeout(() => {
          waiting = h('p.loading', { role: 'status' }, 'Loading');
          element.prepend(waiting);
        }, 400);
      }
    }
    try {
      const data = await load(mine.signal);
      if (stopped || mine.signal.aborted) return;
      settle();
      clear();
      failed.delete(again);
      // A redraw replaces rows and buttons: someone working with the keyboard stays where they were.
      const held = focusPath(element);
      const top = window.scrollY;
      draw(data);
      restoreFocus(element, held);
      // A redraw that empties the page for a moment must not move the reader.
      if (drawn && window.scrollY !== top) window.scrollTo(0, top);
      drawn = true;
      loadedAt = Date.now();
      element.classList.remove('is-loading');
      placeReader();
    } catch (error) {
      if (stopped || error.name === 'AbortError') return;
      settle();
      failed.add(again);
      const denied = error.status === 401 || error.status === 403;
      if (drawn && !denied) {
        // Keep what is on screen and say that it has stopped following.
        if (!stale) {
          stale = h('div.stale', { role: 'status' });
          element.prepend(stale);
        }
        const when = new Date(loadedAt);
        const at = [when.getHours(), when.getMinutes(), when.getSeconds()].map((part) => String(part).padStart(2, '0')).join(':');
        fill(stale, h('span', `${error.status ? error.message : 'The server is not answering.'} This page shows what was loaded at ${at}.`), h('button.btn', { type: 'button', onclick: retryAll }, 'Try again'));
      } else {
        // Nothing to keep, or nothing the reader may still see: a notice stands in.
        clear();
        notice = failure(error, retryAll);
        element.classList.add('is-failed');
        element.prepend(notice);
      }
    } finally {
      if (!mine.signal.aborted) element.removeAttribute('aria-busy');
    }
  }

  const offRange = onRange(() => run(false));
  const offRefresh = onRefresh(() => run(true));
  run(false);

  const stop = () => {
    stopped = true;
    if (controller) controller.abort();
    failed.delete(again);
    settle();
    clear();
    element.classList.remove('is-loading');
    offRange();
    offRefresh();
  };
  /**
   * Load again now, because what `load` asks for changed: a search, an order. What is on
   * screen stays, dimmed, until the answer is in, so a reader who is typing keeps their place.
   */
  stop.reload = () => {
    if (!stopped) run(false);
  };
  return stop;
}
