// One kind of work (requests, jobs, queries, ...) listed by operation.

import { h, fill, icon } from '../core/dom.js';
import { get } from '../core/api.js';
import { href, live, remember } from '../core/router.js';
import { ago, count, dayTime, duration, methodAndName, percent, plural } from '../core/format.js';
import { durationTicks } from '../core/scale.js';
import { rangeWords } from '../core/state.js';
import { spark, timeBars, timeLines } from '../charts/time.js';
import { KINDS, chartPanel, dataTable, failureCell, notice, panel } from '../ui/parts.js';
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


/** An operation's name, with its method apart when it has one. */
function named(row) {
  const [method, name] = methodAndName(row.method, row.name);
  return method ? [h('span.method', method), name] : name;
}

export function operations({ outlet, shell, kind, query }) {
  const meta = KINDS[kind];
  shell.title([{ label: meta.title }]);

  const state = { sort: query.get('sort') || 'total', dir: query.get('dir') || 'desc', search: query.get('search') || '' };
  const series = kind === 'request' ? REQUEST_SERIES : WORK_SERIES;
  const volume = chartPanel({ title: meta.title, make: (el) => timeBars(el, { format: count }), format: count });
  const speed = chartPanel({ title: 'Duration', make: (el) => timeLines(el, { format: duration, ticks: (max) => durationTicks(max, 3) }), format: duration, mark: 'line' });
  const tableHost = h('div');
  const summary = h('p.muted');

  const searchInput = h('input', { type: 'search', placeholder: `Filter by ${meta.item.toLowerCase()}`, value: state.search, 'aria-label': `Filter by ${meta.item.toLowerCase()}` });
  let typing = null;
  searchInput.addEventListener('input', () => {
    clearTimeout(typing);
    typing = setTimeout(() => {
      state.search = searchInput.value.trim();
      reload();
    }, 250);
  });

  fill(outlet, h('div.filters', h('div.field', icon('search'), searchInput), summary), h('div.cols', volume.node, speed.node), panel({ body: tableHost, flush: true }));

  const columns = [
    {
      key: 'name',
      label: meta.item,
      grow: true,
      sortable: true,
      cell: (row) => [
        h('a', { href: href(`${meta.path}/${row.id}`) }, named(row)),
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

  let stop = () => {};
  function reload() {
    remember({ sort: state.sort === 'total' ? null : state.sort, dir: state.dir === 'desc' ? null : state.dir, search: state.search });
    stop();
    stop = live(
      outlet,
      (signal) => get('/operations', { kind, sort: state.sort, dir: state.dir, search: state.search }, signal),
      (data) => {
        const { totals } = data.summary;
        summary.textContent = totals.count
          ? `${plural(totals.count, meta.one, meta.many)} across ${plural(data.total, 'operation')} in ${rangeWords(dayTime)}, ${percent(totals.failed / totals.count)} failed.`
          : '';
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
            empty: state.search ? notice('No match', h('p', `Nothing recorded in this window matches "${state.search}".`)) : notice(`No ${meta.many} in this window`, h('p', EMPTY[kind])),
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
      speed.destroy();
    },
  };
}
