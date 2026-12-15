// The frame around every page: navigation, the time window controls and the tape.

import { h, s, fill, icon } from '../core/dom.js';
import { get } from '../core/api.js';
import { config, PRESETS, getRange, nameTab, onRange, onService, pinService, seen, serviceName, setLive, setPreset, setService, toggleTheme } from '../core/state.js';
import { href, navigate } from '../core/router.js';
import { dayTime } from '../core/format.js';
import { tape } from './tape.js';

// Sections marked `kind` are shown once the application has recorded that kind of work, and
// those marked `others` when the dashboard shows more services than the application itself.
const SECTIONS = [
  {
    items: [
      { path: '/', label: 'Overview' },
      { path: '/services', label: 'Services', others: true },
      { path: '/instances', label: 'Instances', finding: 'memory' },
    ],
  },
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
          const link = h('a.nav-link', { href: href(item.path), hidden: Boolean(item.kind) || (Boolean(item.others) && !config.others) }, item.label, tally);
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

  // Which service the pages are about, when the dashboard shows more than one. Choosing
  // another one keeps the section: its list, since what was open belongs to the service left.
  const picker = h('select', { id: 'service-picker' });
  const pickerField = h('label.field.service-picker', { hidden: true, for: 'service-picker' }, h('span.sr-only', 'Service'), picker);
  picker.addEventListener('change', () => {
    const [section, detail] = location.pathname.slice(config.base.length).split('/').filter(Boolean);
    if (detail) navigate(href(`/${section}`, { service: picker.value }));
    else setService(picker.value);
  });

  // Whose data is shown, and by whom when that is another application.
  const about = h('div');
  const paintAbout = () => {
    nameTab();
    const name = serviceName();
    const own = config.mode !== 'dashboard' && name === config.app;
    fill(
      about,
      h('div.rail-app', name),
      own ? [config.env ? h('div', config.env) : null, config.release ? h('div', `Release ${config.release}`) : null] : h('div', `Shown by ${config.app}`),
    );
  };
  paintAbout();

  const rail = h(
    'aside.rail',
    h('a.brand', { href: href('/'), 'aria-label': 'Observe overview' }, logo(), h('span.brand-name', 'Observe')),
    pickerField,
    nav,
    h(
      'div.rail-foot',
      about,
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
  // The services there are to choose from, with the one in view chosen.
  const offer = () => {
    const names = [...seen.services];
    const current = serviceName();
    if (seen.app && !names.includes(seen.app)) names.unshift(seen.app);
    // One service is nothing to choose from, unless it is not the one in view.
    pickerField.hidden = names.length < 2 && !(names.length === 1 && names[0] !== current);
    fill(picker, names.map((name) => h('option', { value: name, selected: name === current }, name)));
    picker.value = names.includes(current) ? current : names[0] || '';
  };

  // A dashboard with no data of its own has nothing to ask for until a service has
  // recorded: what is drawn around the pages waits for the first one, and so do the pages.
  let answered;
  let found;
  const ready = new Promise((resolve) => {
    answered = resolve;
  });
  const service = new Promise((resolve) => {
    found = resolve;
  });

  const reveal = async () => {
    try {
      const meta = await get('/meta');
      seen.app = meta.app;
      seen.services = meta.services || [];
      // The service the server chose is the one in view from here on, by name.
      if (config.mode === 'dashboard') pinService(seen.app);
      if (seen.app) found();
      offer();
      paintAbout();
      show(meta.kinds);
      try {
        localStorage.setItem('observe-kinds', JSON.stringify(meta.kinds));
      } catch {
        // Not remembered, then.
      }
    } catch {
      // The pages say what is wrong; the navigation just stays as it is.
    } finally {
      answered();
    }
  };
  reveal();
  setInterval(reveal, 60_000);
  // While it waits for its first service, a dashboard looks again every few seconds.
  const looking = setInterval(() => {
    if (seen.app || config.mode !== 'dashboard') clearInterval(looking);
    else reveal();
  }, 5_000);
  // Another service has its own kinds of work, and its own name at the foot.
  onService(() => {
    offer();
    paintAbout();
    reveal();
  });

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
  const tallies = () => {
    tallyUp();
    setInterval(tallyUp, 60_000);
    onRange(tallyUp);
  };
  if (config.mode === 'dashboard') service.then(tallies);
  else tallies();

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
    fill(printed, `${serviceName()}, ${preset ? `the ${preset.words}` : 'the window'} from ${dayTime(range.from)} to ${dayTime(range.to)}`);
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
  if (config.mode === 'dashboard') service.then(() => tape(tapeHost));
  else tape(tapeHost);

  return {
    outlet,
    /** Settled once the server has said which services there are, or could not. */
    ready,
    /** Settled once there is a service to show. */
    service,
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
      nameTab(last.label);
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
