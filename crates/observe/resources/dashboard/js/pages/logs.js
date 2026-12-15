// The lines the application logged.

import { h, fill } from '../core/dom.js';
import { get } from '../core/api.js';
import { href, live, remember } from '../core/router.js';
import { clockMillis, count, day, dayTime, plural } from '../core/format.js';
import { rangeQuery, rangeWords } from '../core/state.js';
import { timeBars } from '../charts/time.js';
import { badge, chartPanel, notice } from '../ui/parts.js';
import { queryFrom, searchBar, searching, withFilter } from '../ui/search.js';

const LEVELS = [
  ['', 'Every level'],
  ['error', 'Errors only'],
  ['warn', 'Warnings and errors'],
  ['info', 'Info and above'],
  ['debug', 'Debug and above'],
];

/** A level as a search writes it. */
const LEVEL_WORDS = { ERROR: 'error', WARN: 'warn', INFO: 'info', DEBUG: 'debug', TRACE: 'trace' };

const EXPORT = [
  { label: 'Time', value: (row) => new Date(row.time).toISOString() },
  { label: 'Level', value: (row) => LEVEL_WORDS[row.level] || row.level },
  { label: 'Target', value: (row) => row.target },
  { label: 'Message', value: (row) => row.message },
  { label: 'Fields', value: (row) => (Object.keys(row.fields || {}).length ? JSON.stringify(row.fields) : '') },
  { label: 'Execution', value: (row) => row.entry || '' },
  { label: 'Instance', value: (row) => row.instance || '' },
];

/** A log level as a badge, or a plain tag for the ordinary levels. */
export function levelBadge(level) {
  if (level === 'ERROR') return badge('critical', 'error');
  if (level === 'WARN') return badge('warning', 'warning');
  return h('span.tag', level.toLowerCase());
}

/** One of a line's own fields, with a way to search for it when its value is a plain one. */
function field(bar, key, value) {
  const text = h('span', `${key}=${typeof value === 'string' ? value : JSON.stringify(value)}`);
  const plain = value !== null && typeof value !== 'object';
  return plain ? withFilter(text, bar, `fields.${key}`, value) : h('span.filterable', text);
}

function line(row, bar) {
  const fields = Object.entries(row.fields || {});
  const level = LEVEL_WORDS[row.level] || row.level.toLowerCase();
  return h(
    'div.log-line',
    h('span.num.muted', { title: dayTime(row.time, true) }, `${day(row.time)} ${clockMillis(row.time)}`),
    h('span', withFilter(levelBadge(row.level), bar, 'level', level)),
    h(
      'div',
      h('div.log-message', row.message),
      h('div.log-fields', withFilter(h('span', row.target), bar, 'target', row.target), fields.map(([key, value]) => field(bar, key, value))),
      row.entry ? h('a', { href: href(`/traces/${row.entry}`), style: { 'font-size': 'var(--fs-12)' } }, 'Open the execution it was written in') : null,
    ),
  );
}

export function logs({ outlet, shell, query }) {
  shell.title([{ label: 'Logs' }]);

  const state = { level: query.get('level') || '', q: queryFrom(query) };
  const summary = h('p.search-note');
  const volume = chartPanel({ title: 'Lines logged', make: (el) => timeBars(el, { format: count }), format: count });
  const list = h('div');
  const older = h('div.table-foot', { hidden: true });
  let rows = [];
  // Older lines stay on screen only while the search, the level and the window they were loaded for last.
  let olderFor = null;
  // The line the next older ones come after. A search that matches lines one by one may
  // have looked further than the last line it found.
  let after = null;
  // Whether the oldest line of that window is on screen, whether older lines are on their
  // way, and whether the last attempt to fetch them failed.
  let ended = false;
  let fetching = false;
  let failed = false;
  // Whether the lines on screen were searched for.
  let searched = false;
  // The lines on screen are those of the search the server last read, which is the one in
  // the bar unless the server could not read that.
  const key = () => `${state.level}|${bar.shown()}|${rangeQuery()}`;

  const level = h('select', { 'aria-label': 'Level', onchange: (event) => ((state.level = event.target.value), reload()) }, LEVELS.map(([value, label]) => h('option', { value, selected: state.level === value }, label)));
  const bar = searchBar({
    list: 'logs',
    value: state.q,
    placeholder: 'Search log lines, for example level >= warn and message: timeout',
    onSearch: (q) => {
      state.q = q;
      reload();
    },
    tools: h('div.field', level),
    rows: () => ({ name: 'logs', columns: EXPORT, rows }),
  });

  fill(outlet, bar.node, summary, volume.node, h('section.panel', h('div.panel-flush', list), older));

  function draw(more) {
    fill(
      list,
      rows.length
        ? rows.map((row) => line(row, bar))
        : searched
          ? notice('No log line matches the search', h('p', 'Widen the window, or change the search.'))
          : notice(
              'No log lines in this window',
              h('p', state.level ? 'Nothing was logged at this level.' : 'Lines your application logs at its log level appear here, tied to the request, job or command they were written in.'),
            ),
    );
    older.hidden = !more || !rows.length;
    fill(
      older,
      h('span', failed ? { role: 'alert' } : {}, failed ? 'Older lines could not be loaded.' : `Showing the latest ${plural(rows.length, 'line')}.`),
      h('button.btn', { type: 'button', disabled: fetching, onclick: loadOlder }, fetching ? 'Loading older lines' : failed ? 'Try again' : 'Load older lines'),
    );
  }

  async function loadOlder() {
    const last = rows[rows.length - 1];
    if (!last || fetching) return;
    const asked = key();
    fetching = true;
    failed = false;
    draw(true);
    try {
      const data = await get('/logs', { level: state.level, q: bar.shown(), before: after ?? last.id });
      // The search or the window changed meanwhile: these lines belong to another list.
      if (asked !== key()) return;
      olderFor = asked;
      rows = rows.concat(data.rows.filter((row) => row.id < last.id));
      after = data.next ?? after;
      ended = !data.more;
    } catch {
      failed = asked === key();
    } finally {
      fetching = false;
      if (asked === key()) draw(!ended);
    }
  }

  let stop = null;
  function reload() {
    remember({ level: state.level, q: bar.forAddress(), search: null });
    // One loop for the page: a new search or order asks it to load again.
    if (stop) {
      stop.reload();
      return;
    }
    stop = live(
      outlet,
      (signal) => searching(bar, (q) => get('/logs', { level: state.level, q }, signal)),
      (data) => {
        searched = data.searched;
        const zero = data.t.map(() => 0);
        const of = (name) => data.series[name] || zero;
        const quiet = data.t.map((_, i) => of('info')[i] + of('debug')[i] + of('trace')[i]);
        const totals = data.totals;
        const all = Object.values(totals).reduce((sum, n) => sum + n, 0);
        const words = rangeWords(dayTime);
        if (data.searched) {
          const found = data.matched ?? all;
          summary.textContent = found ? `${plural(found, 'line')} ${found === 1 ? 'matches' : 'match'} in ${words}.` : `No line matches in ${words}.`;
        } else {
          summary.textContent = `${plural(all, 'line')} in ${words}.`;
        }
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
          {
            legendValues: [count((totals.info || 0) + (totals.debug || 0) + (totals.trace || 0)), count(totals.warning || 0), count(totals.error || 0)],
            noteText: data.searched ? (data.partial ? `The latest ${count(all)} of the lines that match.` : 'The lines that match the search.') : '',
          },
        );
        if (olderFor === key()) {
          const oldest = data.rows.length ? data.rows[data.rows.length - 1].id : Infinity;
          rows = data.rows.concat(rows.filter((row) => row.id < oldest));
          draw(!ended);
        } else {
          olderFor = null;
          ended = false;
          failed = false;
          rows = data.rows;
          after = data.next ?? null;
          draw(data.more);
        }
      },
    );
  }
  reload();

  return {
    destroy() {
      stop();
      volume.destroy();
    },
  };
}
