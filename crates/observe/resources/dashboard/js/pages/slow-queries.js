// Slow queries: the statements that stand out, where they run, and the indexes that
// would help them.

import { h, fill } from '../core/dom.js';
import { get } from '../core/api.js';
import { href, live, remember } from '../core/router.js';
import { ago, count, dayTime, duration, percent, plural } from '../core/format.js';
import { rangeWords } from '../core/state.js';
import { dataTable, notice, panel } from '../ui/parts.js';
import { adviceCell, flagBadges, operationLink, suggestion } from '../ui/findings.js';
import { queryFrom, searchBar, searching } from '../ui/search.js';

const milliseconds = (us) => (us === null || us === undefined ? '' : Math.round(us) / 1000);

const EXPORT = [
  { label: 'Name', value: (row) => row.name },
  { label: 'Statement', value: (row) => row.statement || '' },
  { label: 'Stands out as', value: (row) => (row.flags || []).join(' ') },
  { label: 'Calls', value: (row) => row.count },
  { label: 'Median (ms)', value: (row) => milliseconds(row.p50) },
  { label: '95th percentile (ms)', value: (row) => milliseconds(row.p95) },
  { label: 'Total time (ms)', value: (row) => milliseconds(row.total) },
  { label: 'Share of database time', value: (row) => row.share },
  { label: 'Runs most in', value: (row) => (row.callers[0] ? row.callers[0].name : '') },
];

function lead(data) {
  const { summary } = data;
  const words = rangeWords(dayTime);
  const rules = `A statement is slow when 95% of its runs take longer than ${count(data.slow_ms)} ms, heavy when it takes a fifth of all the time spent in the database, and repeated when one request or job runs it five times or more.`;

  if (!summary.statements) {
    return [h('p.lead', `No statements were recorded in ${words}.`), h('p.lead-note', 'Statements appear here as your application runs them.')];
  }

  // What stands out in the window, whatever a search then finds among it.
  const flagged = summary.flagged;
  if (!flagged) {
    return [h('p.lead', `None of the ${plural(summary.statements, 'statement')} in ${words} stands out.`), h('p.lead-note', rules)];
  }

  const parts = [];
  if (summary.slow) parts.push(`${count(summary.slow)} slow`);
  if (summary.heavy) parts.push(`${count(summary.heavy)} heavy`);
  if (summary.repeated) parts.push(`${count(summary.repeated)} repeated`);
  const found = summary.indexes ? ` ${summary.indexes === 1 ? 'One index' : `${count(summary.indexes)} indexes`} would help.` : '';

  return [
    h('p.lead', `${flagged === 1 ? 'One statement stands' : `${count(flagged)} statements stand`} out of ${count(summary.statements)} in ${words}: ${parts.join(', ')}.${found}`),
    h('p.lead-note', rules),
  ];
}

export function slowQueries({ outlet, shell, query }) {
  shell.title([{ label: 'Slow queries' }]);

  const leadHost = h('div');
  const indexHost = h('div');
  const tableHost = h('div');
  const state = { q: queryFrom(query) };
  let listed = [];

  const bar = searchBar({
    list: 'statements',
    value: state.q,
    placeholder: 'Search the statements that stand out, for example why: repeated or table: orders',
    onSearch: (q) => {
      state.q = q;
      reload();
    },
    rows: () => ({ name: 'slow-queries', columns: EXPORT, rows: listed }),
  });

  fill(outlet, leadHost, bar.node, indexHost, panel({ title: 'Statements that stand out', note: 'By the time they took in this window. Open one for where it runs and what its indexes say.', body: tableHost, flush: true }));

  const columns = [
    {
      key: 'name',
      label: 'Statement',
      grow: true,
      cell: (row) => [
        h('a', { href: href(`/queries/${row.id}`) }, row.name),
        row.statement ? h('div.muted.mono.clip', { title: row.statement }, row.statement) : null,
        (row.advice || []).some((item) => item.verdict !== 'nothing') ? h('div', adviceCell(row.advice)) : null,
      ],
    },
    { key: 'flags', label: 'Stands out as', cell: (row) => flagBadges(row.flags) },
    { key: 'count', label: 'Calls', num: true, cell: (row) => count(row.count) },
    { key: 'p95', label: '95th percentile', num: true, cell: (row) => duration(row.p95) },
    { key: 'total', label: 'Total time', num: true, cell: (row) => [duration(row.total), h('div.muted', `${percent(row.share)} of database time`)] },
    {
      key: 'callers',
      label: 'Runs most in',
      cell: (row) =>
        row.callers.length
          ? [h('div.clip-narrow', operationLink(row.callers[0])), row.repeated ? h('div.muted', `${row.repeated.average} times each, in ${count(row.repeated.executions)} ${row.repeated.executions === 1 ? 'run' : 'runs'}`) : h('div.muted', `last ${row.last_seen ? ago(row.last_seen) : 'unknown'}`)]
          : h('span.muted', '–'),
    },
  ];

  let stop = null;
  function reload() {
    remember({ q: bar.forAddress() });
    // One loop for the page: a new search or order asks it to load again.
    if (stop) {
      stop.reload();
      return;
    }
    stop = live(
      outlet,
      (signal) => searching(bar, (q) => get('/slow-queries', { q }, signal)),
      (data) => {
        listed = data.rows;
        fill(leadHost, lead(data));
        fill(
          indexHost,
          data.indexes.length
            ? panel({
                title: data.indexes.length === 1 ? 'An index that would help' : 'Indexes that would help',
                note: data.searched
                  ? 'For the statements that match the search, from the shape of each one and the indexes its tables have now.'
                  : 'Worked out from the shape of each statement and the indexes its tables have now. Statements that take the most time come first.',
                body: h('div.advice-list', data.indexes.map((item) => suggestion(item))),
              })
            : null,
        );
        fill(
          tableHost,
          dataTable({
            columns,
            rows: data.rows,
            empty: data.searched
              ? notice('No statement that stands out matches the search', h('p', 'Only the statements that are slow, heavy or repeated are searched here. Every statement is on the Queries page.'))
              : data.summary.statements
                ? notice('Nothing stands out in this window', h('p', 'Every statement finished quickly, none took a large share of the time, and none ran over and over inside one request or job.'))
                : notice('No statements in this window', h('p', 'Database statements appear here as your application runs them.')),
          }),
          data.summary.more
            ? h('p.table-foot.muted', `${plural(data.summary.more, 'more statement')} ${data.searched ? 'match' : 'stand out'}. These are the ${count(data.rows.length)} that took the most time.`)
            : null,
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
