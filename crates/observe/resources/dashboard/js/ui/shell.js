// The frame around every page: navigation, the time window controls and the tape.

import { h, s, fill, icon } from '../core/dom.js';
import { get } from '../core/api.js';
import { config, PRESETS, getRange, onRange, setLive, setPreset, toggleTheme } from '../core/state.js';
import { href } from '../core/router.js';
import { dayTime } from '../core/format.js';
import { tape } from './tape.js';

// Sections marked `kind` are shown once the application has recorded that kind of work.
const SECTIONS = [
  { items: [{ path: '/', label: 'Overview' }] },
  {
    heading: 'Activity',
    items: [
      { path: '/requests', label: 'Requests' },
      { path: '/jobs', label: 'Jobs' },
      { path: '/commands', label: 'Commands' },
      { path: '/schedule', label: 'Scheduled tasks' },
      { path: '/ticks', label: 'Ticks', kind: 'tick' },
      { path: '/background', label: 'Background tasks', kind: 'background' },
      { path: '/workflows', label: 'Workflows', kind: 'workflow' },
    ],
  },
  {
    heading: 'Where time goes',
    items: [
      { path: '/queries', label: 'Queries' },
      { path: '/outgoing', label: 'Outgoing requests' },
      { path: '/cache', label: 'Cache', kind: 'cache' },
      { path: '/redis', label: 'Redis', kind: 'redis' },
      { path: '/mail', label: 'Mail', kind: 'mail' },
      { path: '/views', label: 'Views', kind: 'view' },
      { path: '/spans', label: 'Your spans', kind: 'span' },
    ],
  },
  {
    heading: 'Findings',
    items: [
      { path: '/slow-queries', label: 'Slow queries', finding: 'queries' },
      { path: '/functions', label: 'Slow functions', finding: 'functions' },
    ],
  },
  {
    heading: 'Investigate',
    items: [
      { path: '/errors', label: 'Errors' },
      { path: '/traces', label: 'Traces' },
      { path: '/logs', label: 'Logs' },
    ],
  },
];

function logo() {
  return s(
    'svg',
    { viewBox: '0 0 22 22', fill: 'none', 'aria-hidden': 'true' },
    s('circle', { cx: 11, cy: 11, r: 9.25, stroke: 'currentColor', 'stroke-width': 1.5 }),
    s('path.brand-trace', { d: 'M4.5 11.5h3l1.8-4.2 3 8 1.9-3.8h3.3', 'stroke-width': 1.6, 'stroke-linecap': 'round', 'stroke-linejoin': 'round' }),
  );
}

export function shell(root) {
  const links = [];
  const nav = h(
    'nav.nav',
    { 'aria-label': 'Sections' },
    SECTIONS.map((section) =>
      h(
        'div.nav-group',
        section.heading ? h('div.nav-heading', section.heading) : null,
        section.items.map((item) => {
          // A finding carries how many things stand out in the window, once that is known.
          const tally = item.finding ? h('span.nav-count', { hidden: true }) : null;
          const link = h('a.nav-link', { href: href(item.path), hidden: Boolean(item.kind) }, item.label, tally);
          links.push({ link, item, tally });
          return link;
        }),
      ),
    ),
  );

  const themeButton = h('button.btn.btn-quiet', { type: 'button' });
  const paintTheme = () => {
    const dark = document.documentElement.dataset.theme === 'dark';
    fill(themeButton, icon(dark ? 'sun' : 'moon'), dark ? 'Light theme' : 'Dark theme');
  };
  themeButton.addEventListener('click', () => {
    toggleTheme();
    paintTheme();
  });
  paintTheme();
  // The theme also changes with the system setting and with a choice made in another tab.
  new MutationObserver(paintTheme).observe(document.documentElement, { attributes: true, attributeFilter: ['data-theme'] });

  // A visitor who came in with the access token can leave again.
  const signOut = config.token
    ? h('form', { method: 'post', action: `${config.base}/logout` }, h('input', { type: 'hidden', name: '_token', value: config.csrf || '' }), h('button.btn.btn-quiet', { type: 'submit' }, 'Sign out'))
    : null;

  const rail = h(
    'aside.rail',
    h('a.brand', { href: href('/'), 'aria-label': 'Observe overview' }, logo(), h('span.brand-name', 'Observe')),
    nav,
    h(
      'div.rail-foot',
      h('div', h('div.rail-app', config.app), config.env ? h('div', config.env) : null, config.release ? h('div', `Release ${config.release}`) : null),
      themeButton,
      signOut,
      config.version ? h('div', `laravel-observe ${config.version}`) : null,
    ),
  );

  // On a narrow screen the sections are one row that scrolls sideways: keep the current one in view.
  const showCurrent = (link = nav.querySelector('[aria-current="page"]')) => {
    if (link && nav.scrollWidth > nav.clientWidth) nav.scrollLeft += link.getBoundingClientRect().left - nav.getBoundingClientRect().left - (nav.clientWidth - link.offsetWidth) / 2;
  };

  // Show the sections for the kinds of work this application has recorded. What the last
  // visit found is shown at once, so the list does not grow under the pointer on every load.
  const show = (kinds) => {
    for (const { link, item } of links) if (item.kind) link.hidden = !kinds.includes(item.kind);
    showCurrent();
  };
  try {
    show(JSON.parse(localStorage.getItem('observe-kinds')) || []);
  } catch {
    // Nothing remembered, or storage is unavailable: the answer below decides.
  }
  const reveal = async () => {
    try {
      const meta = await get('/meta');
      show(meta.kinds);
      try {
        localStorage.setItem('observe-kinds', JSON.stringify(meta.kinds));
      } catch {
        // Not remembered, then.
      }
    } catch {
      // The pages say what is wrong; the navigation just stays as it is.
    }
  };
  reveal();
  setInterval(reveal, 60_000);

  // How many statements and functions stand out in the window that is shown.
  const tallyUp = async () => {
    try {
      const found = await get('/findings');
      for (const { tally, item } of links) {
        if (!tally) continue;
        const flagged = (found[item.finding] || {}).flagged || 0;
        tally.hidden = !flagged;
        tally.textContent = flagged > 99 ? '99+' : String(flagged);
        tally.title = `${flagged} in this window`;
      }
      // A count that appears widens the row of sections on a phone: keep the current one in view.
      showCurrent();
    } catch {
      // Without the tally the links still lead to the pages.
    }
  };
  tallyUp();
  setInterval(tallyUp, 60_000);
  onRange(tallyUp);

  const title = h('div.topbar-title');
  const presets = h('div.seg', { role: 'group', 'aria-label': 'Time window' });
  const customNote = h('span.window-note');
  const printed = h('p.print-only');
  const liveButton = h('button.btn.live', { type: 'button' }, h('i.live-dot'), 'Live');
  liveButton.addEventListener('click', () => setLive(!(getRange().live && getRange().preset)));

  function paintRange() {
    const range = getRange();
    fill(
      presets,
      PRESETS.map((preset) => h('button', { type: 'button', 'aria-pressed': String(range.preset === preset.key), onclick: () => setPreset(preset.key) }, preset.label)),
    );
    fill(customNote, range.preset ? null : `${dayTime(range.from)} to ${dayTime(range.to)}`);
    // On paper the buttons are gone: the sheet says in words what it shows.
    const preset = PRESETS.find((item) => item.key === range.preset);
    fill(printed, `${config.app}, ${preset ? `the ${preset.words}` : 'the window'} from ${dayTime(range.from)} to ${dayTime(range.to)}`);
    const live = Boolean(range.live && range.preset);
    liveButton.setAttribute('aria-pressed', String(live));
    liveButton.title = live ? 'Updating every few seconds. Press to pause.' : 'Paused. Press to follow new activity.';
    for (const { link, item } of links) link.href = href(item.path);
    rail.querySelector('.brand').href = href('/');
  }
  onRange(paintRange);
  paintRange();

  const tapeHost = h('section.tape', { 'aria-label': 'Recent activity' });
  const outlet = h('main.page', { id: 'outlet' });
  const main = h('div.main', h('header.topbar', title, h('div.topbar-tools', customNote, presets, liveButton)), printed, tapeHost, outlet);

  fill(root, h('div.app', rail, main));
  tape(tapeHost);

  return {
    outlet,
    /** Mark the current section in the navigation. */
    navigated(path) {
      for (const { link, item } of links) {
        const current = item.path === '/' ? path === '/' : path === item.path || path.startsWith(`${item.path}/`);
        if (current) link.setAttribute('aria-current', 'page');
        else link.removeAttribute('aria-current');
        if (current) showCurrent(link);
      }
    },
    /** Set the page heading. Earlier crumbs are links; the last one is the heading. */
    title(crumbs) {
      const last = crumbs[crumbs.length - 1];
      document.title = `${last.label} - ${config.app} - Observe`;
      fill(
        title,
        h(
          'div.crumbs',
          // A link that is cut short on a narrow screen says its whole name when pointed at.
          crumbs.slice(0, -1).map((crumb) => [h('a', { href: href(crumb.path), title: crumb.label }, crumb.label), h('span', { 'aria-hidden': 'true' }, '/')]),
          h('h1', last.method ? [h('span.method', last.method), ' '] : null, last.label),
        ),
      );
    },
  };
}
