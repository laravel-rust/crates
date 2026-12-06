// What stands out about a statement or a function, and what to do about it: the pieces
// shared by the Slow queries and Slow functions pages and by an operation's own page.

import { h, copyButton } from '../core/dom.js';
import { href } from '../core/router.js';
import { count, duration, percent } from '../core/format.js';
import { KINDS, KIND_LABELS, badge, dataTable, notice } from './parts.js';

/** How each thing that stands out is shown: a state and a word, never colour alone. */
const FLAGS = {
  slow: { state: 'serious', label: 'Slow' },
  heavy: { state: 'warning', label: 'Heavy' },
  repeated: { state: 'warning', label: 'Repeated' },
  blocking: { state: 'critical', label: 'Blocks' },
};

export function flagBadges(flags) {
  if (!flags || !flags.length) return h('span.muted', '–');
  return h('span.flags', flags.map((flag) => badge((FLAGS[flag] || {}).state || 'warning', (FLAGS[flag] || {}).label || flag)));
}

/** The page of an operation, by its kind. */
export function operationHref(kind, id) {
  const meta = KINDS[kind];
  return meta ? href(`${meta.path}/${id}`) : null;
}

/** An operation's name as a link to its page, with its kind in front. */
export function operationLink(item) {
  const link = operationHref(item.kind, item.id);
  const label = item.method && item.name.startsWith(`${item.method} `) ? [h('span.method', item.method), item.name.slice(item.method.length + 1)] : item.name;
  return [h('span.tag', KIND_LABELS[item.kind] || item.kind), ' ', link ? h('a', { href: link }, label) : label];
}

const ROLE_WORDS = { filter: 'filters by', join: 'joins on', range: 'takes a range of', sort: 'sorts by', group: 'groups by' };

function list(words) {
  if (words.length < 2) return words.join('');
  return `${words.slice(0, -1).join(', ')} and ${words[words.length - 1]}`;
}

/** "filters by status and sorts by created_at": what a statement does with an index's columns. */
export function roleSentence(columns, roles) {
  const parts = [];
  for (const [role, words] of Object.entries(ROLE_WORDS)) {
    const named = columns.filter((_, i) => roles[i] === role);
    if (named.length) parts.push(`${words} ${list(named)}`);
  }
  return list(parts);
}

const WHY = {
  no_filter: 'reads the whole table: the statement has no condition an index could use.',
  only_unusable: 'has conditions no index can serve: a pattern match, a not-equal, or a function applied to the column.',
  unknown_columns: 'is filtered by columns that could not be matched to it.',
  not_understood: 'is filtered in a way that was not followed: alternatives joined by OR, or a statement inside the statement.',
};

function codeBlock(text, label) {
  return h('div.snippet', h('pre.code', text), copyButton(text, label));
}

/** One index that would help: what it is, why, and the two ways to create it. */
export function suggestion(item, { statements = true } = {}) {
  const helped = statements && item.statements && item.statements.length;
  return h(
    'div.advice',
    h('div.advice-head', badge('warning', 'Index would help'), h('strong.mono', `${item.table} (${item.columns.join(', ')})`)),
    h(
      'p',
      `The statement ${roleSentence(item.columns, item.roles)}, and no index on ${item.table} starts with ${item.columns.length > 1 ? 'these columns' : 'this column'}.`,
      item.extends ? ` ${item.extends} covers only the start of it; once the new index exists that one is no longer needed.` : '',
      item.certain === false ? ' Part of the statement could not be read, so check this against the query plan before you add it.' : '',
    ),
    helped ? h('p.muted', `It would serve ${item.statements.length === 1 ? 'one statement' : `${item.statements.length} statements`} that took ${duration(item.total)} together in this window.`) : null,
    h('div.cols', h('div', h('div.snippet-label', 'In a migration'), codeBlock(item.migration, 'Copy')), h('div', h('div.snippet-label', 'As SQL'), codeBlock(item.sql, 'Copy'))),
  );
}

/** What the indexes say about one statement, table by table. */
export function adviceList(advice) {
  if (!advice || !advice.length) return null;
  return h(
    'div.advice-list',
    advice.map((item) => {
      if (item.verdict === 'suggest') return suggestion(item, { statements: false });
      if (item.verdict === 'served') return h('div.advice', h('div.advice-head', badge('good', 'Uses an index'), h('span', h('strong.mono', item.index), ` on ${item.table}`)));
      return h('div.advice', h('div.advice-head', h('span.tag', 'No index applies'), h('span', h('strong.mono', item.table), ` ${WHY[item.why] || 'cannot be served by an index.'}`)));
    }),
  );
}

/** A short line for a list: the index a statement uses, the one it needs, or neither. */
export function adviceCell(advice) {
  const wanted = (advice || []).filter((item) => item.verdict === 'suggest');
  // A suggestion that a longer one covers names the longer one: that is the index to add.
  const named = [...new Set(wanted.map((item) => `${item.table} (${(item.covered_by ? item.covered_by.columns : item.columns).join(', ')})`))];
  if (named.length) return h('span', badge('warning', 'Add'), ' ', h('span.mono', named.join('; ')));
  const served = (advice || []).filter((item) => item.verdict === 'served');
  if (served.length) return h('span.muted', `Uses ${served.map((item) => item.index).join(', ')}`);
  return h('span.muted', '–');
}

/** How often something ran inside one execution, with a note when it ran over and over. */
function perRun(row) {
  const each = row.per_execution === undefined ? null : row.per_execution;
  const text = each === null ? '–' : each >= 100 ? count(each) : String(each);
  if (!row.repeated_executions) return text;
  return [text, ' ', h('span.muted', `(${row.repeated_average} each in ${count(row.repeated_executions)} of ${count(row.executions)})`)];
}

/** Where an operation runs: the routes, jobs and commands that spend time on it. */
export function runsIn(callers, emptyText) {
  return dataTable({
    rows: callers || [],
    empty: notice('Nothing ran it inside a request, a job or a command', h('p', emptyText || 'It ran on its own in this window, or before this version of the package started keeping track.')),
    columns: [
      { key: 'name', label: 'Runs in', grow: true, cell: (row) => operationLink(row) },
      { key: 'count', label: 'Calls', num: true, cell: (row) => count(row.count) },
      { key: 'each', label: 'Per run', num: true, cell: perRun },
      { key: 'total', label: 'Time spent on it', num: true, cell: (row) => duration(row.total) },
    ],
  });
}

/** What an execution runs: its statements, functions and calls, by the time they take. */
export function runsWhat(children, whole) {
  return dataTable({
    rows: children || [],
    empty: notice('Nothing recorded inside it', h('p', 'Statements, outgoing requests, cache operations and your own functions appear here once it runs them.')),
    columns: [
      {
        key: 'name',
        label: 'What',
        grow: true,
        cell: (row) => [
          operationLink(row),
          row.repeated_executions ? [' ', badge('warning', 'Repeated')] : null,
          row.kind === 'query' && row.detail ? h('div.muted.mono.clip', row.detail) : null,
        ],
      },
      { key: 'count', label: 'Calls', num: true, cell: (row) => count(row.count) },
      { key: 'each', label: 'Per run', num: true, cell: perRun },
      { key: 'total', label: 'Total time', num: true, cell: (row) => duration(row.total) },
      { key: 'share', label: 'Of its time', num: true, cell: (row) => (whole ? percent(Math.min(1, row.total / whole)) : '–') },
    ],
  });
}

/** A sentence about a statement that runs over and over inside one execution. */
export function repeatedNote(repeated) {
  if (!repeated) return null;
  return h(
    'p',
    badge('warning', 'Repeated'),
    ` It ran ${repeated.average} times on average inside ${count(repeated.executions)} of the ${count(repeated.of)} executions that ran it. `,
    'That is usually one query per row of an earlier result. Loading the rows in one statement, with a join or an ',
    h('code', 'in (...)'),
    ' condition, replaces all of them.',
  );
}
