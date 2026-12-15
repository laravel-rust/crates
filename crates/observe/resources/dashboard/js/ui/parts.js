// Building blocks shared by the pages.

import { h, fill, icon } from '../core/dom.js';
import { change, duration, durationParts, percent } from '../core/format.js';
import { href } from '../core/router.js';
import { config } from '../core/state.js';
import { legend, seriesTable } from '../charts/time.js';

/** What the dashboard records, by kind: where it lives and how to talk about it. */
export const KINDS = {
  request: { path: '/requests', title: 'Requests', one: 'request', many: 'requests', item: 'Route' },
  job: { path: '/jobs', title: 'Jobs', one: 'job run', many: 'job runs', item: 'Job' },
  command: { path: '/commands', title: 'Commands', one: 'command run', many: 'command runs', item: 'Command' },
  schedule: { path: '/schedule', title: 'Scheduled tasks', one: 'scheduled run', many: 'scheduled runs', item: 'Task' },
  tick: { path: '/ticks', title: 'Ticks', one: 'tick', many: 'ticks', item: 'Tick' },
  background: { path: '/background', title: 'Background tasks', one: 'background task', many: 'background tasks', item: 'Task' },
  workflow: { path: '/workflows', title: 'Workflows', one: 'workflow advance', many: 'workflow advances', item: 'Workflow' },
  query: { path: '/queries', title: 'Queries', one: 'query', many: 'queries', item: 'Statement' },
  outgoing: { path: '/outgoing', title: 'Outgoing requests', one: 'outgoing request', many: 'outgoing requests', item: 'Destination' },
  cache: { path: '/cache', title: 'Cache', one: 'cache operation', many: 'cache operations', item: 'Operation' },
  redis: { path: '/redis', title: 'Redis', one: 'Redis command', many: 'Redis commands', item: 'Command' },
  mail: { path: '/mail', title: 'Mail', one: 'mail operation', many: 'mail operations', item: 'Operation' },
  view: { path: '/views', title: 'Views', one: 'rendered view', many: 'rendered views', item: 'View' },
  span: { path: '/spans', title: 'Your spans', one: 'span', many: 'spans', item: 'Span' },
};

/** The colour that marks each kind of work inside a trace. Identity, in a fixed order. */
export const KIND_COLORS = {
  request: 'var(--series-muted)',
  job: 'var(--series-muted)',
  command: 'var(--series-muted)',
  schedule: 'var(--series-muted)',
  tick: 'var(--series-muted)',
  background: 'var(--series-muted)',
  workflow: 'var(--series-muted)',
  other: 'var(--series-muted)',
  span: 'var(--series-1)',
  step: 'var(--series-1)',
  query: 'var(--series-2)',
  outgoing: 'var(--series-3)',
  cache: 'var(--series-4)',
  redis: 'var(--series-4)',
  mail: 'var(--series-5)',
  sms: 'var(--series-5)',
  view: 'var(--series-7)',
};

export const KIND_LABELS = {
  span: 'Your spans',
  step: 'Workflow step',
  query: 'Database',
  outgoing: 'Outgoing requests',
  cache: 'Cache',
  redis: 'Redis',
  mail: 'Mail',
  sms: 'SMS',
  view: 'Views',
  other: 'Handler and framework',
  request: 'Request',
  job: 'Job',
  command: 'Command',
  schedule: 'Scheduled task',
  tick: 'Tick',
  background: 'Background task',
  workflow: 'Workflow',
};

/** The address of an execution's own page. One that another service ran says which service. */
export function entryHref(row) {
  return href(`/traces/${row.id}`, config.others && row.service ? { service: row.service } : {});
}

/**
 * Which of the requests an execution made were answered by a service this dashboard shows:
 * a map from the span of each such request to the execution that answered it.
 *
 * `others` are the executions on the trace that say this one called them. A span and an
 * answer belong together when the method and the path are the same and the answer started
 * while the span was open, give or take what two machines' clocks can differ by.
 */
export function answeredBy(entry, spans, others) {
  const SLACK = 2_000;
  const pathOf = (span) => {
    try {
      return new URL((span.attrs || {})['url.full']).pathname;
    } catch {
      return null;
    }
  };
  const open = spans.filter((span) => span.kind === 'outgoing').map((span) => ({ span, path: pathOf(span), method: span.name.split(' ')[0] }));
  const found = new Map();
  for (const other of [...others].sort((a, b) => a.started_at - b.started_at)) {
    if (other.kind !== 'request' || other.parent !== entry.id) continue;
    const offset = other.started_at - entry.started_at;
    let best = null;
    for (const candidate of open) {
      if (found.has(candidate.span.id) || candidate.path !== other.path || (other.method && candidate.method !== other.method)) continue;
      const from = candidate.span.start / 1000;
      const to = from + candidate.span.duration / 1000;
      if (offset < from - SLACK || offset > to + SLACK) continue;
      const distance = Math.abs(offset - from);
      if (!best || distance < best.distance) best = { candidate, distance };
    }
    if (best) found.set(best.candidate.span.id, other);
  }
  return found;
}

/** The way from a request to what the service that answered it did. */
export function answerLink(answer, own = null) {
  if (!answer) return null;
  // A request the application made to itself was answered by one of its own processes.
  const itself = !answer.service || answer.service === own;
  return h(
    'p.answer',
    `${itself ? 'This application' : answer.service} answered it in ${duration(answer.duration)}. `,
    h('a', { href: entryHref(answer) }, itself ? 'Open the request it answered' : `Open what ${answer.service} did`),
  );
}

/** What one execution of each kind is called in a sentence. */
export const KIND_NOUNS = { request: 'Request', job: 'Job run', command: 'Command', schedule: 'Scheduled run', tick: 'Tick', background: 'Background task', workflow: 'Workflow advance' };

/** Fills that are light enough to need dark text on them. */
export const DARK_INK = new Set(['cache', 'redis']);

/** A state badge: icon, word and wash together, so colour never stands alone. */
export function badge(state, text) {
  return h('span.state', { dataset: { state } }, icon(state === 'none' ? 'neutral' : state), text);
}

/** How serious a share of failures is. */
export function failureState(share) {
  if (!share) return 'none';
  if (share >= 0.05) return 'critical';
  if (share >= 0.01) return 'serious';
  return 'warning';
}

/** An HTTP status as a badge: server errors critical, client errors warning, the rest plain. */
export function statusBadge(status) {
  if (status === null || status === undefined) return h('span.muted', '–');
  if (status >= 500) return badge('critical', String(status));
  if (status >= 400) return badge('warning', String(status));
  return h('span.tag.num', String(status));
}

/** The outcome of one execution as a badge. */
export function outcomeBadge(entry) {
  if (entry.kind === 'request' && entry.status) return statusBadge(entry.status);
  return entry.failed ? badge('critical', 'Failed') : h('span.tag', 'Finished');
}

/** A failure share as a figure with a thin bar beside it. */
export function failureCell(failed, total) {
  const share = total ? failed / total : 0;
  const state = failureState(share);
  return h(
    'span',
    { title: `${failed} of ${total} failed` },
    h('span.meter', { dataset: { state }, 'aria-hidden': 'true' }, h('span', { style: { width: `${Math.min(100, Math.max(share ? 6 : 0, share * 100))}%` } })),
    ' ',
    h('span.num', percent(share)),
  );
}

/** A duration with its unit set smaller, for stat values. */
export function durationValue(us) {
  const [value, unit] = durationParts(us);
  return [value, unit ? h('span.stat-unit', unit) : null];
}

/**
 * One figure with a label and, when there is something to compare with, how it
 * moved against the period before. `upIsGood` decides the tone of the change.
 */
export function stat({ label, value, now, before, upIsGood = null, note }) {
  const moved = change(now, before);
  let delta = null;
  if (moved) {
    const tone = moved.direction === 0 || upIsGood === null ? 'flat' : (moved.direction > 0) === upIsGood ? 'good' : 'bad';
    delta = h('div.stat-delta', { dataset: { tone } }, moved.direction ? icon(moved.direction > 0 ? 'up' : 'down') : null, `${moved.text} than the period before`);
  } else if (note) {
    delta = h('div.stat-delta', note);
  }
  return h('div.stat', h('div.stat-label', label), h('div.stat-value', value), delta);
}

/** A white sheet with a heading. `tools` sit at the right of the heading. */
export function panel({ title, note, tools, body, flush = false }) {
  return h(
    'section.panel',
    title || tools ? h('div.panel-head', h('div', title ? h('h2', title) : null, note ? h('p', note) : null), tools ? h('div.panel-tools', tools) : null) : null,
    h(flush ? 'div.panel-flush' : 'div.panel-body', body),
  );
}

/**
 * A panel holding a time chart, its legend, and a switch to the same data as a table.
 * `make(container)` creates the chart and returns `{ update, destroy }`.
 */
export function chartPanel({ title, note, make, format, mark = 'rect' }) {
  const plot = h('div');
  const legendHost = h('div');
  const tableHost = h('div', { hidden: true });
  const noteNode = h('p', note || '');
  let data = null;
  let asTable = false;

  const toggle = h('button.btn.btn-quiet', { type: 'button', 'aria-pressed': 'false' }, icon('table'), 'Table');
  toggle.addEventListener('click', () => {
    asTable = !asTable;
    toggle.setAttribute('aria-pressed', String(asTable));
    plot.hidden = asTable;
    tableHost.hidden = !asTable;
    if (asTable && data) fill(tableHost, seriesTable(data, format));
  });

  const node = h(
    'section.panel',
    h('div.panel-head', h('div', h('h2', title), noteNode), h('div.panel-tools', toggle)),
    h('div.panel-body', legendHost, plot, tableHost),
  );
  const chart = make(plot);

  return {
    node,
    update(next, { legendValues, noteText } = {}) {
      data = next;
      if (noteText !== undefined) noteNode.textContent = noteText;
      fill(legendHost, next.series.length > 1 ? legend(next.series.map((series, i) => ({ ...series, value: legendValues ? legendValues[i] : undefined })), mark) : null);
      chart.update(next);
      if (asTable) fill(tableHost, seriesTable(next, format));
    },
    destroy() {
      chart.destroy();
    },
  };
}

/** A notice for an empty or unavailable view: what is going on and what to do next. */
export function notice(title, ...body) {
  return h('div.notice', h('h2', title), body);
}

/**
 * A table whose sortable columns ask the caller to sort.
 * `columns`: `[{ key, label, num, grow, sortable, cell(row) }]`.
 */
export function dataTable({ columns, rows, sort, dir, onSort, empty }) {
  if (!rows.length) return empty || notice('Nothing to show', h('p', 'No rows match this window and these filters.'));
  const head = columns.map((column) => {
    const cls = `${column.num ? 'col-num' : ''}`;
    if (!column.sortable) return h('th', { scope: 'col', class: cls }, column.label);
    const activeSort = sort === column.key;
    const button = h(
      'button.sort',
      { type: 'button', onclick: () => onSort(column.key, activeSort && dir === 'desc' ? 'asc' : 'desc') },
      column.label,
      activeSort ? icon(dir === 'asc' ? 'asc' : 'desc') : null,
    );
    if (activeSort) button.setAttribute('aria-sort', dir === 'asc' ? 'ascending' : 'descending');
    return h('th', { scope: 'col', class: cls, 'aria-sort': activeSort ? (dir === 'asc' ? 'ascending' : 'descending') : null }, button);
  });
  const body = rows.map((row) => h('tr', columns.map((column) => h('td', { class: `${column.num ? 'col-num num' : ''} ${column.grow ? 'col-grow' : ''}` }, column.cell(row)))));
  return h('div.table-wrap', h('table.table', h('thead', h('tr', head)), h('tbody', body)));
}

/** A keyed description list. Pairs with an empty value are left out. */
export function facts(pairs) {
  return h('dl.kv', pairs.filter(([, value]) => value !== null && value !== undefined && value !== '').map(([key, value]) => [h('dt', key), h('dd', value)]));
}

const SQL_WORDS = /\b(select|insert|update|delete|from|where|and|or|join|left|right|inner|outer|on|group by|order by|limit|offset|values|into|set|returning|having|as|in|is|not|null|distinct|union|begin|commit|rollback|savepoint|release|create|alter|drop|table|index)\b/gi;

/** A SQL statement with its keywords and placeholders marked. Values never reach the dashboard. */
export function sql(statement) {
  const node = h('pre.code');
  let last = 0;
  for (const match of statement.matchAll(new RegExp(`${SQL_WORDS.source}|\\?|\\$\\d+`, 'gi'))) {
    if (match.index > last) node.appendChild(document.createTextNode(statement.slice(last, match.index)));
    const placeholder = match[0] === '?' || match[0].startsWith('$');
    node.appendChild(h(placeholder ? 'span.ph' : 'span.kw', match[0]));
    last = match.index + match[0].length;
  }
  if (last < statement.length) node.appendChild(document.createTextNode(statement.slice(last)));
  return node;
}
