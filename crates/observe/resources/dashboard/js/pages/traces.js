// Search single executions: requests, job runs, commands and scheduled runs.

import { h, fill } from '../core/dom.js';
import { get } from '../core/api.js';
import { href, live, remember } from '../core/router.js';
import { count, dayTime, duration, methodAndName, plural } from '../core/format.js';
import { rangeWords } from '../core/state.js';
import { KIND_NOUNS, dataTable, notice, outcomeBadge, panel } from '../ui/parts.js';
import { kqlTest, moreRows, queryFrom, searchBar, searching, withFilter } from '../ui/search.js';

const ORDERS = [
  { key: 'latest', label: 'Latest first' },
  { key: 'slowest', label: 'Slowest first' },
];

/** How many executions the list shows at first, and with each step further. */
const STEP = 50;
const MOST = 500;

const EXPORT = [
  { label: 'Started', value: (row) => new Date(row.started_at).toISOString() },
  { label: 'Kind', value: (row) => row.kind },
  { label: 'Method', value: (row) => row.method || '' },
  { label: 'Name', value: (row) => methodAndName(row.method, row.name)[1] },
  { label: 'Path', value: (row) => row.path || '' },
  { label: 'Status', value: (row) => row.status ?? '' },
  { label: 'Failed', value: (row) => row.failed },
  { label: 'Duration (ms)', value: (row) => Math.round(row.duration) / 1000 },
  { label: 'Spans', value: (row) => row.spans },
  { label: 'User', value: (row) => row.user || '' },
  { label: 'Error', value: (row) => row.error || '' },
  { label: 'Trace', value: (row) => row.trace_id },
  { label: 'Execution', value: (row) => row.id },
];

/**
 * What an address from before this page took queries asked for, as tests of a query: the
 * kind, the least duration in milliseconds, the user, the trace, and only the failed ones.
 */
function oldTests(query) {
  const least = Number(query.get('min'));
  return [
    query.get('kind') ? kqlTest('kind', query.get('kind')) : null,
    least > 0 ? `duration >= ${least}ms` : null,
    query.get('user') ? kqlTest('user', query.get('user')) : null,
    query.get('trace') ? kqlTest('trace', query.get('trace')) : null,
    query.get('order') === 'failed' ? 'failed: true' : null,
  ];
}

export function traces({ outlet, shell, query }) {
  shell.title([{ label: 'Traces' }]);

  const state = {
    order: query.get('order') === 'slowest' ? 'slowest' : 'latest',
    q: queryFrom(query, oldTests(query)),
    shown: STEP,
  };
  const tableHost = h('div');
  const summary = h('p.search-note');
  const orders = h('div.seg', { role: 'group', 'aria-label': 'Order' });
  let listed = [];

  const bar = searchBar({
    list: 'executions',
    value: state.q,
    placeholder: 'Search executions, for example status >= 500 or duration > 1s',
    onSearch: (q) => {
      Object.assign(state, { q, shown: STEP });
      reload();
    },
    tools: orders,
    rows: () => ({ name: 'executions', columns: EXPORT, rows: listed }),
  });

  fill(outlet, bar.node, summary, panel({ body: tableHost, flush: true }));

  const columns = [
    { key: 'started', label: 'Started', cell: (row) => h('a', { href: href(`/traces/${row.id}`), style: { 'text-decoration': 'none', 'font-weight': '500' } }, dayTime(row.started_at, true)) },
    { key: 'kind', label: 'Kind', cell: (row) => withFilter(h('span.muted', KIND_NOUNS[row.kind] || row.kind), bar, 'kind', row.kind) },
    {
      key: 'name',
      label: 'What',
      grow: true,
      cell: (row) => {
        const [method, name] = methodAndName(row.method, row.name);
        return [withFilter(h('span', method ? [h('span.method', method), name] : name), bar, 'name', name), row.error ? h('div.muted', row.error) : null];
      },
    },
    {
      key: 'outcome',
      label: 'Outcome',
      cell: (row) => (row.kind === 'request' && row.status ? withFilter(outcomeBadge(row), bar, 'status', row.status) : withFilter(outcomeBadge(row), bar, 'failed', row.failed)),
    },
    { key: 'duration', label: 'Took', num: true, cell: (row) => duration(row.duration) },
    { key: 'spans', label: 'Spans', num: true, cell: (row) => row.spans },
    { key: 'user', label: 'User', cell: (row) => (row.user ? withFilter(h('span', row.user), bar, 'user', row.user) : h('span.muted', '–')) },
  ];

  let stop = null;
  function reload() {
    fill(
      orders,
      ORDERS.map((item) => h('button', { type: 'button', 'aria-pressed': String(state.order === item.key), onclick: () => ((state.order = item.key), reload()) }, item.label)),
    );
    // What an old address said in other ways is part of the query now.
    remember({ q: bar.forAddress(), order: state.order === 'latest' ? null : state.order, search: null, kind: null, min: null, user: null, trace: null });
    // One loop for the page: a new search or order asks it to load again.
    if (stop) {
      stop.reload();
      return;
    }
    stop = live(
      outlet,
      (signal) => searching(bar, (q) => get('/entries', { order: state.order, q, total: true, limit: state.shown }, signal)),
      (data) => {
        listed = data.rows;
        // A trace or an execution that is named in full is looked up whenever it ran.
        const where = data.anytime ? `whenever ${data.total === 1 ? 'it' : 'they'} ran, not only in this window` : `in ${rangeWords(dayTime)}`;
        const some = data.total > data.rows.length ? ` These are the ${count(data.rows.length)} ${state.order === 'slowest' ? 'slowest' : 'latest'}.` : '';
        if (!data.searched) summary.textContent = data.total ? `${plural(data.total, 'execution')} kept ${where}.${some}` : '';
        else if (!data.total) summary.textContent = data.anytime ? 'No execution matches, whenever it ran.' : `No execution matches ${where}.`;
        else summary.textContent = `${plural(data.total, 'execution')} ${data.total === 1 ? 'matches' : 'match'}${data.anytime ? ',' : ''} ${where}.${some}`;
        fill(
          tableHost,
          dataTable({
            rows: data.rows,
            empty: data.searched
              ? notice(
                  'No execution matches the search',
                  h('p', data.anytime ? 'It was looked for whenever it ran. Single executions are kept for a limited time; the figures on the other pages cover everything.' : 'Widen the window, or change the search. Single executions are kept for a limited time; the figures on the other pages cover everything.'),
                )
              : notice('No executions in this window', h('p', 'Every request, job, command and scheduled task your application runs appears here.')),
            columns,
          }),
          moreRows({
            shown: data.rows.length,
            total: data.total,
            most: MOST,
            noun: 'executions',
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
    },
  };
}
