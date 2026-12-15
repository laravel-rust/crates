// One kind of work (requests, jobs, queries, ...) listed by operation.

import { h, fill } from '../core/dom.js';
import { get } from '../core/api.js';
import { href, live, remember } from '../core/router.js';
import { ago, count, dayTime, duration, methodAndName, percent, plural } from '../core/format.js';
import { durationTicks } from '../core/scale.js';
import { rangeWords } from '../core/state.js';
import { spark, timeBars, timeLines } from '../charts/time.js';
import { KINDS, chartPanel, dataTable, failureCell, notice, panel } from '../ui/parts.js';
import { moreRows, queryFrom, searchBar, searching, withFilter } from '../ui/search.js';
import { DURATION_SERIES, REQUEST_SERIES, chartData } from './overview.js';

const WORK_SERIES = [
  { key: 'ok', label: 'Finished', color: 'var(--series-muted)' },
  { key: 'failed', label: 'Failed', color: 'var(--critical)' },
];

const EMPTY = {
  request: 'Open any page of your application and its route appears here within a few seconds.',
  job: 'Jobs appear here when a queue worker runs them. Dispatch one, then start `queue:work`.',
  command: 'Console commands appear here after they run.',
  schedule: 'Scheduled tasks appear here each time the scheduler runs one.',
  tick: 'Ticks appear here each time one runs in the server or a queue worker.',
  background: 'Work started with `task::background` appears here.',
  workflow: 'Workflows appear here each time a run advances.',
  query: 'Database statements appear here as your application runs them.',
  outgoing: 'Requests your application sends with the HTTP client appear here, grouped by destination.',
  cache: 'Cache reads and writes appear here as they happen.',
  redis: 'Redis commands appear here as they run.',
  mail: 'Messages appear here when your application renders or sends mail.',
  view: 'Views appear here as they are rendered.',
  span: 'Spans you open in your own code with `tracing` appear here, grouped by name.',
};

/** A search that makes sense for each kind of work, shown in its empty search bar. */
const EXAMPLE = {
  request: 'name: /checkout/* and p95 > 200ms',
  job: 'failure > 1 or p95 > 1s',
  query: 'statement: orders and calls > 100',
  outgoing: 'name: *stripe* and failed > 0',
};

/** How many operations the list shows at first, and with each step further. */
const STEP = 50;
const MOST = 500;

const iso = (ms) => (ms ? new Date(ms).toISOString() : '');
const milliseconds = (us) => (us === null || us === undefined ? '' : Math.round(us) / 1000);

const EXPORT = [
  { label: 'Name', value: (row) => methodAndName(row.method, row.name)[1] },
  { label: 'Method', value: (row) => row.method || '' },
  { label: 'Detail', value: (row) => row.detail || '' },
  { label: 'Calls', value: (row) => row.count },
  { label: 'Failed', value: (row) => row.failed },
  { label: 'Median (ms)', value: (row) => milliseconds(row.p50) },
  { label: '95th percentile (ms)', value: (row) => milliseconds(row.p95) },
  { label: 'Total time (ms)', value: (row) => milliseconds(row.total) },
  { label: 'Last seen', value: (row) => iso(row.last_seen) },
];

export function operations({ outlet, shell, kind, query }) {
  const meta = KINDS[kind];
  shell.title([{ label: meta.title }]);

  const state = { sort: query.get('sort') || 'total', dir: query.get('dir') || 'desc', q: queryFrom(query), shown: STEP };
  const series = kind === 'request' ? REQUEST_SERIES : WORK_SERIES;
  const volume = chartPanel({ title: meta.title, make: (el) => timeBars(el, { format: count }), format: count });
  const speed = chartPanel({ title: 'Duration', make: (el) => timeLines(el, { format: duration, ticks: (max) => durationTicks(max, 3) }), format: duration, mark: 'line' });
  const tableHost = h('div');
  const summary = h('p.search-note');
  let listed = [];

  const bar = searchBar({
    list: 'operations',
    value: state.q,
    placeholder: `Search ${meta.many}, for example ${EXAMPLE[kind] || 'p95 > 200ms and calls > 100'}`,
    onSearch: (q) => {
      Object.assign(state, { q, shown: STEP });
      reload();
    },
    rows: () => ({ name: meta.path.slice(1), columns: EXPORT, rows: listed }),
  });

  fill(outlet, bar.node, summary, h('div.cols', volume.node, speed.node), panel({ body: tableHost, flush: true }));

  /** An operation's name, with its method apart when it has one. */
  const named = (row) => {
    const [method, name] = methodAndName(row.method, row.name);
    return withFilter(h('a', { href: href(`${meta.path}/${row.id}`) }, method ? [h('span.method', method), name] : name), bar, 'name', name);
  };

  const columns = [
    {
      key: 'name',
      label: meta.item,
      grow: true,
      sortable: true,
      cell: (row) => [
        named(row),
        row.detail && kind !== 'request' ? h('div.muted.mono', { style: { 'max-width': 'min(34rem, 38vw)', overflow: 'hidden', 'text-overflow': 'ellipsis', 'white-space': 'nowrap' } }, row.detail) : null,
      ],
    },
    { key: 'count', label: 'Calls', num: true, sortable: true, cell: (row) => count(row.count) },
    { key: 'failure', label: 'Failed', num: true, sortable: true, cell: (row) => failureCell(row.failed, row.count) },
    { key: 'p50', label: 'Median', num: true, sortable: true, cell: (row) => duration(row.p50) },
    { key: 'p95', label: '95th percentile', num: true, sortable: true, cell: (row) => duration(row.p95) },
    { key: 'total', label: 'Total time', num: true, sortable: true, cell: (row) => duration(row.total) },
    { key: 'spark', label: 'Calls over the window', cell: (row) => spark(row.spark) },
    { key: 'last_seen', label: 'Last seen', sortable: true, cell: (row) => h('span.muted', row.last_seen ? ago(row.last_seen) : '–') },
  ];

  let stop = null;
  function reload() {
    remember({ sort: state.sort === 'total' ? null : state.sort, dir: state.dir === 'desc' ? null : state.dir, q: bar.forAddress(), search: null });
    // One loop for the page: a new search or order asks it to load again.
    if (stop) {
      stop.reload();
      return;
    }
    stop = live(
      outlet,
      (signal) => searching(bar, (q) => get('/operations', { kind, sort: state.sort, dir: state.dir, q, limit: state.shown }, signal)),
      (data) => {
        listed = data.rows;
        const { totals } = data.summary;
        const found = `${plural(totals.count, meta.one, meta.many)} across ${plural(data.total, 'operation')}`;
        if (data.searched) summary.textContent = totals.count ? `${found} match in ${rangeWords(dayTime)}, ${percent(totals.failed / totals.count)} failed.` : `Nothing matches in ${rangeWords(dayTime)}.`;
        else summary.textContent = totals.count ? `${found} in ${rangeWords(dayTime)}, ${percent(totals.failed / totals.count)} failed.` : '';
        volume.update(chartData(data.summary.series, data, series), {
          legendValues: kind === 'request' ? [count(totals.count - totals.failed - totals.client), count(totals.client), count(totals.failed)] : [count(totals.count - totals.failed), count(totals.failed)],
        });
        speed.update(chartData(data.summary.series, data, DURATION_SERIES), { legendValues: [duration(totals.p50), duration(totals.p95)] });
        fill(
          tableHost,
          dataTable({
            columns,
            rows: data.rows,
            sort: state.sort,
            dir: state.dir,
            onSort: (key, dir) => {
              Object.assign(state, { sort: key, dir });
              reload();
            },
            empty: data.searched
              ? notice('Nothing matches the search', h('p', `No ${meta.one} recorded in this window matches it. Widen the window, or change the search.`))
              : notice(`No ${meta.many} in this window`, h('p', EMPTY[kind])),
          }),
          moreRows({
            shown: data.rows.length,
            total: data.total,
            most: MOST,
            noun: 'operations',
            onMore: () => {
              state.shown = Math.min(MOST, state.shown + STEP);
              reload();
            },
          }),
        );
      },
    );
  }
  reload();

  return {
    destroy() {
      stop();
      volume.destroy();
      speed.destroy();
    },
  };
}
