// Errors, grouped by what they are and where they come from.

import { h, fill } from '../core/dom.js';
import { get } from '../core/api.js';
import { href, live, remember } from '../core/router.js';
import { ago, count, dayTime, plural } from '../core/format.js';
import { rangeWords } from '../core/state.js';
import { spark, timeBars } from '../charts/time.js';
import { badge, chartPanel, dataTable, notice, panel } from '../ui/parts.js';
import { queryFrom, searchBar, searching, withFilter } from '../ui/search.js';

const STATES = [
  { key: 'open', label: 'Open' },
  { key: 'resolved', label: 'Resolved' },
  { key: 'ignored', label: 'Ignored' },
  { key: 'all', label: 'All' },
];

const EXPORT = [
  { label: 'Type', value: (row) => row.type },
  { label: 'Message', value: (row) => row.message },
  { label: 'Location', value: (row) => row.location || '' },
  { label: 'State', value: (row) => row.state },
  { label: 'In this window', value: (row) => row.count },
  { label: 'Ever', value: (row) => row.total },
  { label: 'First seen', value: (row) => new Date(row.first_seen).toISOString() },
  { label: 'Last seen', value: (row) => new Date(row.last_seen).toISOString() },
  { label: 'First release', value: (row) => row.first_release || '' },
  { label: 'Last release', value: (row) => row.last_release || '' },
];

/** An error group's state as a badge. */
export function stateBadge(state) {
  if (state === 'resolved') return badge('good', 'Resolved');
  if (state === 'ignored') return badge('none', 'Ignored');
  return badge('critical', 'Open');
}

export function errors({ outlet, shell, query }) {
  shell.title([{ label: 'Errors' }]);

  const state = { state: query.get('state') || 'open', q: queryFrom(query) };
  const states = h('div.seg', { role: 'group', 'aria-label': 'State' });
  const summary = h('p.search-note');
  const volume = chartPanel({ title: 'Reported errors', make: (el) => timeBars(el, { format: count }), format: count });
  const tableHost = h('div');
  let listed = [];

  const bar = searchBar({
    list: 'errors',
    value: state.q,
    placeholder: 'Search errors, for example message: timeout and count > 10',
    onSearch: (q) => {
      state.q = q;
      reload();
    },
    tools: states,
    rows: () => ({ name: 'errors', columns: EXPORT, rows: listed }),
  });

  fill(outlet, bar.node, summary, volume.node, panel({ body: tableHost, flush: true }));

  const columns = [
    {
      key: 'error',
      label: 'Error',
      grow: true,
      cell: (row) => [
        h('a', { href: href(`/errors/${row.id}`) }, row.message),
        h('div.muted', withFilter(h('span', row.type), bar, 'type', row.type)),
        row.location ? h('div.muted.mono', withFilter(h('span', row.location), bar, 'location', row.location)) : null,
      ],
    },
    { key: 'state', label: 'State', cell: (row) => stateBadge(row.state) },
    { key: 'count', label: 'In this window', num: true, cell: (row) => count(row.count) },
    { key: 'spark', label: 'Over the window', cell: (row) => spark(row.spark) },
    { key: 'total', label: 'Ever', num: true, cell: (row) => count(row.total) },
    { key: 'first', label: 'First seen', cell: (row) => h('span.muted', { title: dayTime(row.first_seen, true) }, ago(row.first_seen)) },
    { key: 'last', label: 'Last seen', cell: (row) => h('span.muted', { title: dayTime(row.last_seen, true) }, ago(row.last_seen)) },
  ];

  /** The states, with the one in view pressed. A search that names a state looks in all of them. */
  function drawStates(inView) {
    fill(
      states,
      STATES.map((item) => h('button', { type: 'button', 'aria-pressed': String(inView === item.key), onclick: () => ((state.state = item.key), reload()) }, item.label)),
    );
  }

  let stop = null;
  function reload() {
    drawStates(state.state);
    remember({ state: state.state === 'open' ? null : state.state, q: bar.forAddress(), search: null });
    // One loop for the page: a new search or order asks it to load again.
    if (stop) {
      stop.reload();
      return;
    }
    stop = live(
      outlet,
      (signal) => searching(bar, (q) => get('/errors', { state: state.state, q }, signal)),
      (data) => {
        listed = data.rows;
        drawStates(data.state);
        const words = rangeWords(dayTime);
        summary.textContent = data.searched
          ? `${plural(data.matched, 'error')} ${data.matched === 1 ? 'matches' : 'match'}, reported ${plural(data.total, 'time')} in ${words}.`
          : `${plural(data.total, 'error')} reported in ${words}.`;
        volume.update(
          { from: data.from, to: data.to, slot: data.slot, t: data.series.t, series: [{ label: 'Reported', color: 'var(--critical)', values: data.series.count }] },
          { noteText: data.searched ? 'The errors that match the search.' : '' },
        );
        fill(
          tableHost,
          dataTable({
            rows: data.rows,
            empty: data.searched
              ? notice('No error matches the search', h('p', data.state === 'all' ? 'Change the search to see others.' : 'Only errors in the selected state are searched, unless the search names a state.'))
              : state.state === 'open'
                ? notice('No open errors', h('p', 'Errors your application reports appear here, grouped, with the executions they happened in.'))
                : notice('Nothing here', h('p', 'No error is in this state.')),
            columns,
          }),
          data.matched > data.rows.length ? h('p.table-foot.muted', `${plural(data.matched - data.rows.length, 'more error')} match. These are the ${count(data.rows.length)} that happened most in this window.`) : null,
        );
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
