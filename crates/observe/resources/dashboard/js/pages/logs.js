// The lines the application logged.

import { h, fill, icon } from '../core/dom.js';
import { get } from '../core/api.js';
import { href, live } from '../core/router.js';
import { clockMillis, count, day, dayTime, plural } from '../core/format.js';
import { rangeQuery, rangeWords } from '../core/state.js';
import { timeBars } from '../charts/time.js';
import { badge, chartPanel, notice, panel } from '../ui/parts.js';

const LEVELS = [
  ['', 'Every level'],
  ['error', 'Errors only'],
  ['warn', 'Warnings and errors'],
  ['info', 'Info and above'],
  ['debug', 'Debug and above'],
];

/** A log level as a badge, or a plain tag for the ordinary levels. */
export function levelBadge(level) {
  if (level === 'ERROR') return badge('critical', 'error');
  if (level === 'WARN') return badge('warning', 'warning');
  return h('span.tag', level.toLowerCase());
}

function line(row) {
  const fields = Object.entries(row.fields || {});
  return h(
    'div.log-line',
    h('span.num.muted', { title: dayTime(row.time, true) }, `${day(row.time)} ${clockMillis(row.time)}`),
    h('span', levelBadge(row.level)),
    h(
      'div',
      h('div.log-message', row.message),
      h('div.log-fields', row.target, fields.length ? `  ${fields.map(([key, value]) => `${key}=${typeof value === 'string' ? value : JSON.stringify(value)}`).join('  ')}` : ''),
      row.entry ? h('a', { href: href(`/traces/${row.entry}`), style: { 'font-size': 'var(--fs-12)' } }, 'Open the execution it was written in') : null,
    ),
  );
}

export function logs({ outlet, shell, query }) {
  shell.title([{ label: 'Logs' }]);

  const state = { level: query.get('level') || '', search: query.get('search') || '' };
  const summary = h('p.muted');
  const volume = chartPanel({ title: 'Lines logged', make: (el) => timeBars(el, { format: count }), format: count });
  const list = h('div');
  const older = h('div.table-foot', { hidden: true });
  let rows = [];
  let typing = null;
  // Older lines stay on screen only while the filters and the window they were loaded for last.
  let olderFor = null;
  const key = () => `${state.level}|${state.search}|${rangeQuery()}`;

  const level = h('select', { 'aria-label': 'Level', onchange: (event) => ((state.level = event.target.value), reload()) }, LEVELS.map(([value, label]) => h('option', { value, selected: state.level === value }, label)));
  const search = h('input', {
    type: 'search',
    placeholder: 'Message, target or field',
    value: state.search,
    'aria-label': 'Filter log lines',
    oninput: (event) => {
      state.search = event.target.value.trim();
      clearTimeout(typing);
      typing = setTimeout(reload, 250);
    },
  });

  fill(outlet, h('div.filters', h('div.field', level), h('div.field', icon('search'), search), summary), volume.node, h('section.panel', h('div.panel-flush', list), older));

  function draw(more) {
    fill(
      list,
      rows.length
        ? rows.map(line)
        : notice(
            'No log lines in this window',
            h('p', state.level || state.search ? 'Nothing matches the level and the filter.' : 'Lines your application logs at its log level appear here, tied to the request, job or command they were written in.'),
          ),
    );
    older.hidden = !more;
    fill(older, h('span', `Showing the latest ${plural(rows.length, 'line')}.`), h('button.btn', { type: 'button', onclick: loadOlder }, 'Load older lines'));
  }

  async function loadOlder() {
    const last = rows[rows.length - 1];
    if (!last) return;
    const data = await get('/logs', { level: state.level, search: state.search, before: last.id });
    olderFor = key();
    rows = rows.concat(data.rows);
    draw(data.more);
  }

  let stop = () => {};
  function reload() {
    stop();
    stop = live(
      outlet,
      (signal) => get('/logs', { level: state.level, search: state.search }, signal),
      (data) => {
        const zero = data.t.map(() => 0);
        const of = (name) => data.series[name] || zero;
        const quiet = data.t.map((_, i) => of('info')[i] + of('debug')[i] + of('trace')[i]);
        const totals = data.totals;
        const all = Object.values(totals).reduce((sum, n) => sum + n, 0);
        summary.textContent = `${plural(all, 'line')} in ${rangeWords(dayTime)}.`;
        volume.update(
          {
            from: data.from,
            to: data.to,
            slot: data.slot,
            t: data.t,
            series: [
              { label: 'Info and below', color: 'var(--series-muted)', values: quiet },
              { label: 'Warnings', color: 'var(--warning)', values: of('warning') },
              { label: 'Errors', color: 'var(--critical)', values: of('error') },
            ],
          },
          { legendValues: [count((totals.info || 0) + (totals.debug || 0) + (totals.trace || 0)), count(totals.warning || 0), count(totals.error || 0)] },
        );
        if (olderFor === key()) {
          const oldest = data.rows.length ? data.rows[data.rows.length - 1].id : Infinity;
          rows = data.rows.concat(rows.filter((row) => row.id < oldest));
        } else {
          olderFor = null;
          rows = data.rows;
        }
        draw(data.more || rows.length > data.rows.length);
      },
    );
  }
  reload();

  return {
    destroy() {
      stop();
      clearTimeout(typing);
      volume.destroy();
    },
  };
}
