// Overview: how the application is doing in the chosen window.

import { h, fill } from '../core/dom.js';
import { get } from '../core/api.js';
import { href, live } from '../core/router.js';
import { ago, count, dayTime, duration, percent, plural, rate } from '../core/format.js';
import { durationTicks } from '../core/scale.js';
import { rangeWords } from '../core/state.js';
import { timeBars, timeLines } from '../charts/time.js';
import { ranked, segments } from '../charts/shape.js';
import { DARK_INK, KIND_COLORS, KIND_LABELS, badge, chartPanel, durationValue, notice, panel, stat } from '../ui/parts.js';

export const REQUEST_SERIES = [
  { key: 'ok', label: 'Answered', color: 'var(--series-muted)' },
  { key: 'client', label: 'Client errors (4xx)', color: 'var(--warning)' },
  { key: 'failed', label: 'Server errors (5xx)', color: 'var(--critical)' },
];

export const DURATION_SERIES = [
  { key: 'p50', label: 'Median', color: 'var(--series-1)' },
  { key: 'p95', label: '95th percentile', color: 'var(--series-2)' },
];

/** Shape a server series into what the time charts take. */
export function chartData(source, range, defs) {
  return { from: range.from, to: range.to, slot: range.slot, t: source.t, series: defs.map((def) => ({ label: def.label, color: def.color, values: source[def.key] })) };
}

function lead(data) {
  const { totals } = data.requests;
  const words = rangeWords(dayTime);
  if (!totals.count) {
    return [h('p.lead', `No requests were recorded in ${words}.`), h('p.lead-note', 'Open any page of your application and it appears here within a few seconds. Jobs, commands and scheduled tasks are listed in their own sections.')];
  }
  const share = totals.failed / totals.count;
  let sentence = `Every request in ${words} was answered without a server error.`;
  if (share >= 0.05) sentence = `${percent(share)} of requests failed in ${words}.`;
  else if (totals.failed) sentence = `Requests are being answered, with ${plural(totals.failed, 'server error')} in ${words}.`;
  return [
    h('p.lead', sentence),
    h('p.lead-note', `${plural(totals.count, 'request')} at ${rate(totals.count, data.to - data.from)}. Half finished within ${duration(totals.p50)} and 95% within ${duration(totals.p95)}.`),
  ];
}

export function overview({ outlet, shell }) {
  shell.title([{ label: 'Overview' }]);

  const leadHost = h('div');
  const statsHost = h('div.stats');
  const volume = chartPanel({ title: 'Requests', make: (el) => timeBars(el, { format: count }), format: count });
  const speed = chartPanel({ title: 'Response time', make: (el) => timeLines(el, { format: duration, ticks: (max) => durationTicks(max, 3) }), format: duration, mark: 'line' });
  const slowHost = h('div');
  const busyHost = h('div');
  const timeHost = h('div');
  const errorsHost = h('div');
  const findingsHost = h('div');

  fill(
    outlet,
    leadHost,
    statsHost,
    h('div.cols', volume.node, speed.node),
    h(
      'div.cols',
      panel({ title: 'Slowest routes', note: 'By the time 95% of their requests finish within', body: slowHost }),
      panel({ title: 'Busiest routes', note: 'By number of requests', body: busyHost }),
      h(
        'div',
        { style: { display: 'grid', gap: '1.25rem' } },
        panel({ title: 'Where request time goes', body: timeHost }),
        panel({ title: 'What stands out', body: findingsHost, flush: true }),
        panel({ title: 'Open errors', body: errorsHost, flush: true }),
      ),
    ),
  );

  // Statements and functions that stand out in the window, with the way to them.
  const stopFindings = live(
    findingsHost,
    (signal) => get('/findings', {}, signal),
    (found) => {
      const line = (path, text, tally) => h('a', { href: href(path) }, h('span', text), h('span.num', tally ? badge('warning', count(tally)) : h('span.muted', '0')));
      const growing = (found.memory || {}).flagged || 0;
      const quiet = !found.queries.flagged && !found.functions.flagged && !growing;
      fill(
        findingsHost,
        quiet
          ? h('div.panel-body', badge('good', 'Nothing stands out'), h('p.muted', { style: { 'margin-top': '0.375rem' } }, 'No statement is slow, heavy or repeated, no function is slow or keeps a thread, and no process keeps taking more memory.'))
          : h(
              'div.findings',
              line('/slow-queries', 'Slow statements', found.queries.slow),
              line('/slow-queries', 'Statements that take a large share of database time', found.queries.heavy),
              line('/slow-queries', 'Statements run once per row', found.queries.repeated),
              line('/functions', 'Slow functions and handlers', found.functions.slow),
              line('/functions', 'Functions and handlers that block the runtime', found.functions.blocking),
              line('/instances', 'Processes whose memory keeps growing', growing),
            ),
      );
    },
  );

  const stop = live(
    outlet,
    (signal) => get('/overview', {}, signal),
    (data) => {
      const { totals, previous, series } = data.requests;
      fill(leadHost, lead(data));
      fill(
        statsHost,
        stat({ label: 'Requests', value: count(totals.count), now: totals.count, before: previous.count }),
        stat({ label: 'Server errors', value: percent(totals.count ? totals.failed / totals.count : 0), now: totals.count ? totals.failed / totals.count : 0, before: previous.count ? previous.failed / previous.count : null, upIsGood: false, note: `${count(totals.failed)} in this window` }),
        stat({ label: 'Median response', value: durationValue(totals.p50), now: totals.p50, before: previous.p50, upIsGood: false }),
        stat({ label: '95th percentile', value: durationValue(totals.p95), now: totals.p95, before: previous.p95, upIsGood: false }),
        stat({ label: 'Job runs', value: count(data.jobs.totals.count), note: data.jobs.totals.failed ? `${plural(data.jobs.totals.failed, 'run')} failed` : 'none failed' }),
        stat({ label: 'Open errors', value: count(data.errors.open), note: data.errors.fresh ? `${count(data.errors.fresh)} first seen in this window` : 'none new in this window' }),
      );

      volume.update(chartData(series, data, REQUEST_SERIES), { legendValues: [count(totals.count - totals.failed - totals.client), count(totals.client), count(totals.failed)] });
      speed.update(chartData(series, data, DURATION_SERIES), { legendValues: [duration(totals.p50), duration(totals.p95)] });

      const empty = notice('No requests yet', h('p', 'Routes are ranked here once requests arrive in this window.'));
      fill(slowHost, data.slowest.length ? ranked(data.slowest.map((row) => ({ label: row.name, href: href(`/requests/${row.id}`), value: row.p95 })), duration, 'var(--series-2)') : empty);
      fill(busyHost, data.busiest.length ? ranked(data.busiest.map((row) => ({ label: row.name, href: href(`/requests/${row.id}`), value: row.count })), count, 'var(--series-muted)') : empty.cloneNode(true));
      fill(timeHost, segments(data.time.map((part) => ({ label: KIND_LABELS[part.kind] || part.kind, color: KIND_COLORS[part.kind] || KIND_COLORS.other, value: part.total, darkInk: DARK_INK.has(part.kind) }))));
      fill(
        errorsHost,
        data.latest_errors.length
          ? h(
              'div.table-wrap',
              h(
                'table.table',
                h('tbody', data.latest_errors.map((error) => h('tr', h('td.col-grow', h('a', { href: href(`/errors/${error.id}`) }, error.message), h('div.muted', error.type)), h('td.col-num.num', count(error.count)), h('td.muted', ago(error.last_seen))))),
              ),
            )
          : h('div.panel-body', badge('good', 'No open errors')),
      );
    },
  );

  return {
    destroy() {
      stop();
      stopFindings();
      volume.destroy();
      speed.destroy();
    },
  };
}
