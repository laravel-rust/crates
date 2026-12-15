// One operation: a route, a job, a statement, a destination.

import { h, fill, icon, copyButton } from '../core/dom.js';
import { get } from '../core/api.js';
import { href, live } from '../core/router.js';
import { count, dayTime, duration, methodAndName, percent } from '../core/format.js';
import { durationTicks } from '../core/scale.js';
import { timeBars, timeLines } from '../charts/time.js';
import { distribution, distributionTable, segments } from '../charts/shape.js';
import { DARK_INK, KINDS, KIND_COLORS, KIND_LABELS, chartPanel, dataTable, durationValue, entryHref, notice, outcomeBadge, panel, sql, stat } from '../ui/parts.js';
import { adviceList, repeatedNote, runsIn, runsWhat } from '../ui/findings.js';
import { kqlTest } from '../ui/search.js';
import { DURATION_SERIES, REQUEST_SERIES, chartData } from './overview.js';

const WORK_SERIES = [
  { key: 'ok', label: 'Finished', color: 'var(--series-muted)' },
  { key: 'failed', label: 'Failed', color: 'var(--critical)' },
];

/** The kinds of work that are executions of their own, with single runs to open. */
const EXECUTIONS = new Set(['request', 'job', 'command', 'schedule', 'tick', 'background', 'workflow']);

const ORDERS = [
  { key: 'latest', label: 'Latest' },
  { key: 'slowest', label: 'Slowest' },
  { key: 'failed', label: 'Failed' },
];

/** The table of single executions shared by this page and the trace search. */
/**
 * A list of executions. `services` adds a column that says which service ran each: for
 * the executions of one trace, which can pass through several.
 */
export function entriesTable(rows, empty, { services = false } = {}) {
  return dataTable({
    rows,
    empty,
    columns: [
      { key: 'started', label: 'Started', cell: (row) => h('a', { href: entryHref(row), style: { 'text-decoration': 'none', 'font-weight': '500' } }, dayTime(row.started_at, true)) },
      ...(services ? [{ key: 'service', label: 'Service', cell: (row) => row.service || h('span.muted', '–') }] : []),
      { key: 'name', label: 'What', cell: (row) => { const [method, name] = methodAndName(row.method, row.name); return method ? [h('span.method', method), row.path || name] : name; } },
      { key: 'outcome', label: 'Outcome', cell: (row) => outcomeBadge(row) },
      { key: 'duration', label: 'Took', num: true, cell: (row) => duration(row.duration) },
      { key: 'user', label: 'User', cell: (row) => row.user || h('span.muted', 'Not signed in') },
      { key: 'error', label: 'What went wrong', grow: true, cell: (row) => (row.error ? row.error : h('span.muted', '–')) },
    ],
  });
}

export function operation({ outlet, shell, kind, params }) {
  const meta = KINDS[kind];
  shell.title([{ label: meta.title, path: meta.path }, { label: 'Loading' }]);

  const statsHost = h('div.stats');
  const series = kind === 'request' ? REQUEST_SERIES : WORK_SERIES;
  const volume = chartPanel({ title: 'Calls', make: (el) => timeBars(el, { format: count }), format: count });
  const speed = chartPanel({ title: 'Duration', make: (el) => timeLines(el, { format: duration, ticks: (max) => durationTicks(max, 3) }), format: duration, mark: 'line' });

  const spreadPlot = h('div');
  const spreadTable = h('div', { hidden: true });
  const spreadToggle = h('button.btn.btn-quiet', { type: 'button', 'aria-pressed': 'false' }, icon('table'), 'Table');
  const spread = distribution(spreadPlot);
  let buckets = [];
  spreadToggle.addEventListener('click', () => {
    const asTable = spreadToggle.getAttribute('aria-pressed') !== 'true';
    spreadToggle.setAttribute('aria-pressed', String(asTable));
    spreadPlot.hidden = asTable;
    spreadTable.hidden = !asTable;
    if (asTable) fill(spreadTable, distributionTable(buckets));
  });
  const timeHost = h('div');
  const timePanel = panel({ title: 'Where its time goes', body: timeHost });

  const tabs = h('div.tabs', { role: 'tablist' });
  const entriesHost = h('div');
  // The same executions on the Traces page, where they can be searched further.
  const inTraces = h('a.btn', { hidden: true }, 'Search them in Traces');
  let order = 'latest';
  let stopEntries = () => {};

  function loadEntries() {
    fill(
      tabs,
      ORDERS.map((item) =>
        h('button', { type: 'button', role: 'tab', 'aria-selected': String(order === item.key), onclick: () => ((order = item.key), loadEntries()) }, item.label),
      ),
    );
    stopEntries();
    stopEntries = live(
      entriesHost,
      (signal) => get('/entries', { operation: params.id, order }, signal),
      (data) => fill(entriesHost, entriesTable(data.rows, notice(order === 'failed' ? 'Nothing failed in this window' : 'No executions kept for this window', h('p', order === 'failed' ? 'Failed executions are listed here with what went wrong.' : 'Single executions are kept for a limited time; the figures above cover the whole window.')))),
    );
  }

  const detailHost = h('div');
  const adviceHost = h('div');
  const threadHost = h('div.stats');
  const relationsHost = h('div');

  fill(
    outlet,
    detailHost,
    adviceHost,
    statsHost,
    threadHost,
    h('div.cols', volume.node, speed.node),
    h('div.cols', panel({ title: 'How durations are spread', tools: spreadToggle, body: [spreadPlot, spreadTable] }), timePanel),
    relationsHost,
    EXECUTIONS.has(kind) ? h('section.panel', { 'aria-label': 'Single executions' }, h('div.panel-head', h('h2', 'Single executions'), h('div.panel-tools', inTraces)), tabs, entriesHost) : null,
  );

  const stop = live(
    outlet,
    (signal) => get(`/operations/${encodeURIComponent(params.id)}`, {}, signal),
    (data) => {
      const { totals, previous } = data;
      const op = data.operation;
      shell.title([{ label: meta.title, path: meta.path }, { label: methodAndName(op.method, op.name)[1], method: methodAndName(op.method, op.name)[0] }]);
      inTraces.href = href('/traces', { q: `kind: ${kind} and ${kqlTest('name', op.name)}` });
      inTraces.hidden = false;
      const share = totals.count ? totals.failed / totals.count : 0;
      fill(detailHost, op.detail && kind === 'query' ? panel({ title: 'Statement', note: 'Values are replaced with ? before a statement is stored.', tools: copyButton(op.detail, 'Copy statement'), body: sql(op.detail) }) : null);
      fill(
        statsHost,
        stat({ label: 'Calls', value: count(totals.count), now: totals.count, before: previous.count }),
        stat({ label: 'Failed', value: percent(share), now: share, before: previous.count ? previous.failed / previous.count : null, upIsGood: false, note: `${count(totals.failed)} in this window` }),
        stat({ label: 'Median', value: durationValue(totals.p50), now: totals.p50, before: previous.p50, upIsGood: false }),
        stat({ label: '95th percentile', value: durationValue(totals.p95), now: totals.p95, before: previous.p95, upIsGood: false }),
        stat({ label: 'Slowest', value: durationValue(totals.max) }),
        stat({ label: 'Total time', value: durationValue(totals.sum) }),
      );
      volume.update(chartData(data.series, data, series), {
        legendValues: kind === 'request' ? [count(totals.count - totals.failed - totals.client), count(totals.client), count(totals.failed)] : [count(totals.count - totals.failed), count(totals.failed)],
      });
      speed.update(chartData(data.series, data, DURATION_SERIES), { legendValues: [duration(totals.p50), duration(totals.p95)] });
      buckets = data.distribution;
      spread.update({ buckets, marks: totals.count ? [{ value: totals.p50, label: 'Median' }, { value: totals.p95, label: '95%' }] : [] });
      if (!spreadTable.hidden) fill(spreadTable, distributionTable(buckets));
      // For a statement: what its tables' indexes say, and whether it runs once per row.
      const repeated = repeatedNote(data.repeated);
      const advice = adviceList(data.advice);
      fill(adviceHost, repeated || advice ? panel({ title: 'Indexes and how it is run', note: 'From the shape of the statement and the indexes its tables have now.', body: [repeated, advice] }) : null);

      // What the runtime saw, for executions and functions that were ever on a thread.
      const timed = (EXECUTIONS.has(kind) || kind === 'span') && totals.count && totals.busy;
      threadHost.hidden = !timed;
      if (timed) {
        fill(
          threadHost,
          stat({ label: 'Its own code', value: durationValue(totals.own / totals.count), note: 'per call, outside the spans it opens' }),
          stat({ label: 'On a thread', value: durationValue(totals.busy / totals.count), note: `per call, ${percent(Math.min(1, totals.busy / totals.sum))} of its time` }),
          stat({
            label: 'Blocked the runtime',
            value: count(totals.stalls),
            note: data.blocking_ms ? `${totals.stalls === 1 ? 'time' : 'times'} its own code kept a thread for ${data.blocking_ms} ms or more` : 'the check is switched off',
          }),
        );
      }

      fill(
        relationsHost,
        EXECUTIONS.has(kind)
          ? panel({ title: 'What it runs', note: 'Statements, calls and functions inside it, by the time they took in this window.', body: runsWhat(data.children, totals.sum), flush: true })
          : panel({ title: 'Where it runs', note: 'The routes, jobs and commands that spent the most time on it in this window.', body: runsIn(data.callers), flush: true }),
      );

      timePanel.hidden = !data.time.length;
      fill(timeHost, segments(data.time.map((part) => ({ label: KIND_LABELS[part.kind] || part.kind, color: KIND_COLORS[part.kind] || KIND_COLORS.other, value: part.total, darkInk: DARK_INK.has(part.kind) }))));
    },
  );
  if (EXECUTIONS.has(kind)) loadEntries();

  return {
    destroy() {
      stop();
      stopEntries();
      volume.destroy();
      speed.destroy();
      spread.destroy();
    },
  };
}
