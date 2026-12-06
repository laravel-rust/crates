// Errors, grouped by what they are and where they come from.

import { h, fill, icon } from '../core/dom.js';
import { get } from '../core/api.js';
import { href, live, remember } from '../core/router.js';
import { ago, count, dayTime, plural } from '../core/format.js';
import { rangeWords } from '../core/state.js';
import { spark, timeBars } from '../charts/time.js';
import { badge, chartPanel, dataTable, notice, panel } from '../ui/parts.js';

const STATES = [
  { key: 'open', label: 'Open' },
  { key: 'resolved', label: 'Resolved' },
  { key: 'ignored', label: 'Ignored' },
  { key: 'all', label: 'All' },
];

/** An error group's state as a badge. */
export function stateBadge(state) {
  if (state === 'resolved') return badge('good', 'Resolved');
  if (state === 'ignored') return badge('none', 'Ignored');
  return badge('critical', 'Open');
}

export function errors({ outlet, shell, query }) {
  shell.title([{ label: 'Errors' }]);

  const state = { state: query.get('state') || 'open', search: query.get('search') || '' };
  const states = h('div.seg', { role: 'group', 'aria-label': 'State' });
  const summary = h('p.muted');
  const volume = chartPanel({ title: 'Reported errors', make: (el) => timeBars(el, { format: count }), format: count });
  const tableHost = h('div');
  const searchInput = h('input', { type: 'search', placeholder: 'Filter by type, message or place', value: state.search, 'aria-label': 'Filter errors' });
  let typing = null;
  searchInput.addEventListener('input', () => {
    clearTimeout(typing);
    typing = setTimeout(() => {
      state.search = searchInput.value.trim();
      reload();
    }, 250);
  });

  fill(outlet, h('div.filters', states, h('div.field', icon('search'), searchInput), summary), volume.node, panel({ body: tableHost, flush: true }));

  let stop = () => {};
  function reload() {
    fill(
      states,
      STATES.map((item) => h('button', { type: 'button', 'aria-pressed': String(state.state === item.key), onclick: () => ((state.state = item.key), reload()) }, item.label)),
    );
    remember({ state: state.state === 'open' ? null : state.state, search: state.search });
    stop();
    stop = live(
      outlet,
      (signal) => get('/errors', { state: state.state, search: state.search }, signal),
      (data) => {
        summary.textContent = `${plural(data.total, 'error')} reported in ${rangeWords(dayTime)}.`;
        volume.update({ from: data.from, to: data.to, slot: data.slot, t: data.series.t, series: [{ label: 'Reported', color: 'var(--critical)', values: data.series.count }] });
        fill(
          tableHost,
          dataTable({
            rows: data.rows,
            empty:
              state.state === 'open' && !state.search
                ? notice('No open errors', h('p', 'Errors your application reports appear here, grouped, with the executions they happened in.'))
                : notice('Nothing matches', h('p', 'No error is in this state, or none matches the filter.')),
            columns: [
              {
                key: 'error',
                label: 'Error',
                grow: true,
                cell: (row) => [h('a', { href: href(`/errors/${row.id}`) }, row.message), h('div.muted', row.type), row.location ? h('div.muted.mono', row.location) : null],
              },
              { key: 'state', label: 'State', cell: (row) => stateBadge(row.state) },
              { key: 'count', label: 'In this window', num: true, cell: (row) => count(row.count) },
              { key: 'spark', label: 'Over the window', cell: (row) => spark(row.spark) },
              { key: 'total', label: 'Ever', num: true, cell: (row) => count(row.total) },
              { key: 'first', label: 'First seen', cell: (row) => h('span.muted', { title: dayTime(row.first_seen, true) }, ago(row.first_seen)) },
              { key: 'last', label: 'Last seen', cell: (row) => h('span.muted', { title: dayTime(row.last_seen, true) }, ago(row.last_seen)) },
            ],
          }),
        );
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
