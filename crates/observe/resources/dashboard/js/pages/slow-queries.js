// Slow queries: the statements that stand out, where they run, and the indexes that
// would help them.

import { h, fill } from '../core/dom.js';
import { get } from '../core/api.js';
import { href, live } from '../core/router.js';
import { ago, count, dayTime, duration, percent, plural } from '../core/format.js';
import { rangeWords } from '../core/state.js';
import { dataTable, notice, panel } from '../ui/parts.js';
import { adviceCell, flagBadges, operationLink, suggestion } from '../ui/findings.js';

function lead(data) {
  const { summary } = data;
  const words = rangeWords(dayTime);
  const rules = `A statement is slow when 95% of its runs take longer than ${count(data.slow_ms)} ms, heavy when it takes a fifth of all the time spent in the database, and repeated when one request or job runs it five times or more.`;

  if (!summary.statements) {
    return [h('p.lead', `No statements were recorded in ${words}.`), h('p.lead-note', 'Statements appear here as your application runs them.')];
  }

  const flagged = data.rows.length + summary.more;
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

export function slowQueries({ outlet, shell }) {
  shell.title([{ label: 'Slow queries' }]);

  const leadHost = h('div');
  const indexHost = h('div');
  const tableHost = h('div');

  fill(outlet, leadHost, indexHost, panel({ title: 'Statements that stand out', note: 'By the time they took in this window. Open one for where it runs and what its indexes say.', body: tableHost, flush: true }));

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

  const stop = live(
    outlet,
    (signal) => get('/slow-queries', {}, signal),
    (data) => {
      fill(leadHost, lead(data));
      fill(
        indexHost,
        data.indexes.length
          ? panel({
              title: data.indexes.length === 1 ? 'An index that would help' : 'Indexes that would help',
              note: 'Worked out from the shape of each statement and the indexes its tables have now. Statements that take the most time come first.',
              body: h('div.advice-list', data.indexes.map((item) => suggestion(item))),
            })
          : null,
      );
      fill(
        tableHost,
        dataTable({
          columns,
          rows: data.rows,
          empty: data.summary.statements
            ? notice('Nothing stands out in this window', h('p', 'Every statement finished quickly, none took a large share of the time, and none ran over and over inside one request or job.'))
            : notice('No statements in this window', h('p', 'Database statements appear here as your application runs them.')),
        }),
        data.summary.more ? h('p.table-foot.muted', `${plural(data.summary.more, 'more statement')} stand out. These are the ${count(data.rows.length)} that took the most time.`) : null,
      );
    },
  );

  return {
    destroy() {
      stop();
    },
  };
}
