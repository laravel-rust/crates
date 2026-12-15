// Slow functions: the application's own functions, with the ones that are slow or keep a
// thread first, and the handlers whose own code does the same.

import { h, fill } from '../core/dom.js';
import { get } from '../core/api.js';
import { href, live, remember } from '../core/router.js';
import { count, dayTime, duration, percent, plural } from '../core/format.js';
import { rangeWords } from '../core/state.js';
import { dataTable, notice, panel } from '../ui/parts.js';
import { flagBadges, operationHref, operationLink } from '../ui/findings.js';
import { queryFrom, searchBar, searching, withFilter } from '../ui/search.js';

const milliseconds = (us) => (us === null || us === undefined ? '' : Math.round(us) / 1000);

const EXPORT = [
  { label: 'Function', value: (row) => row.name },
  { label: 'Kind', value: (row) => row.kind || 'function' },
  { label: 'Module', value: (row) => row.module || '' },
  { label: 'Location', value: (row) => row.location || '' },
  { label: 'Stands out as', value: (row) => (row.flags || []).join(' ') },
  { label: 'Calls', value: (row) => row.count },
  { label: 'Median (ms)', value: (row) => milliseconds(row.p50) },
  { label: '95th percentile (ms)', value: (row) => milliseconds(row.p95) },
  { label: 'Total time (ms)', value: (row) => milliseconds(row.total) },
  { label: 'Its own code (ms)', value: (row) => milliseconds(row.own) },
  { label: 'Times it blocked', value: (row) => row.stalls },
];

function lead(data) {
  const { summary } = data;
  const words = rangeWords(dayTime);
  const rules = [
    `A function is slow when 95% of its calls take longer than ${count(data.slow_ms)} ms.`,
    data.blocking_ms ? ` It blocks when its own code keeps a thread for ${count(data.blocking_ms)} ms or more in one stretch, without yielding to the runtime: every other request waiting for that thread waits as long.` : '',
  ].join('');

  if (!summary.functions && !summary.handlers) {
    return [h('p.lead', `No functions of your own were recorded in ${words}, and no handler stands out.`), h('p.lead-note', rules)];
  }

  const parts = [];
  if (summary.slow) parts.push(`${plural(summary.slow, 'function is', 'functions are')} slow`);
  if (summary.blocking) parts.push(`${plural(summary.blocking, 'function keeps', 'functions keep')} a thread for too long`);
  if (summary.handlers) parts.push(`the own code of ${plural(summary.handlers, 'handler')} stands out`);
  const sentence = parts.length > 1 ? `${parts.slice(0, -1).join(', ')} and ${parts[parts.length - 1]}` : parts[0];

  return [
    h('p.lead', sentence ? `In ${words}, ${sentence}.` : `None of the ${plural(summary.functions, 'function')} in ${words} is slow or keeps a thread.`),
    h('p.lead-note', rules),
  ];
}

function howTo() {
  return [
    h('p', 'Laravel times your statements, outgoing requests, cache and mail. What your own code does with the rest of the time is one block until you name its parts. Two ways to name one:'),
    h('pre.code', 'let report = laravel_observe::measure("build_report", build_report(month)).await;\nlet total = laravel_observe::measure_sync("sum_totals", || sum(&rows));'),
    h('pre.code', '#[tracing::instrument(skip_all)]\nasync fn build_report(month: u32) -> Report {\n    // ...\n}'),
  ];
}

export function functions({ outlet, shell, query }) {
  shell.title([{ label: 'Slow functions' }]);

  const leadHost = h('div');
  const functionsHost = h('div');
  const handlersHost = h('div');
  const state = { q: queryFrom(query) };
  let listed = [];

  const bar = searchBar({
    list: 'functions',
    value: state.q,
    placeholder: 'Search functions and handlers, for example why: blocking or function: render_*',
    onSearch: (q) => {
      state.q = q;
      reload();
    },
    rows: () => ({ name: 'functions', columns: EXPORT, rows: listed }),
  });

  fill(
    outlet,
    leadHost,
    bar.node,
    panel({ title: 'Your functions', note: 'Functions you measure or instrument. The ones that are slow or keep a thread come first, then by the time they took.', body: functionsHost, flush: true }),
    panel({
      title: 'Handlers whose own code stands out',
      note: 'A handler\'s own code is what is left of its time after statements, outgoing requests, cache, mail and the functions above.',
      body: handlersHost,
      flush: true,
    }),
  );

  const functionColumns = [
    {
      key: 'name',
      label: 'Function',
      grow: true,
      cell: (row) => [withFilter(h('a', { href: href(`/spans/${row.id}`) }, row.name), bar, 'function', row.name), h('div.muted.mono.clip', [row.module, row.location].filter(Boolean).join(' · ') || '')],
    },
    { key: 'flags', label: 'Stands out as', cell: (row) => flagBadges(row.flags) },
    { key: 'count', label: 'Calls', num: true, cell: (row) => count(row.count) },
    { key: 'p95', label: '95th percentile', num: true, cell: (row) => [duration(row.p95), h('div.muted', `median ${duration(row.p50)}`)] },
    { key: 'total', label: 'Total time', num: true, cell: (row) => [duration(row.total), h('div.muted', row.total ? `${percent(Math.min(1, row.own / row.total))} its own code` : '')] },
    { key: 'busy', label: 'On a thread per call', num: true, cell: (row) => (row.count ? duration(row.busy / row.count) : '–') },
    { key: 'stalls', label: 'Times it blocked', num: true, cell: (row) => (row.stalls ? count(row.stalls) : h('span.muted', '0')) },
    { key: 'callers', label: 'Called most from', cell: (row) => (row.callers.length ? h('div.clip-narrow', operationLink(row.callers[0])) : h('span.muted', '–')) },
  ];

  const handlerColumns = [
    { key: 'name', label: 'Handler', grow: true, cell: (row) => operationLink(row) },
    { key: 'flags', label: 'Stands out as', cell: (row) => flagBadges(row.flags) },
    { key: 'count', label: 'Calls', num: true, cell: (row) => count(row.count) },
    { key: 'p95', label: '95th percentile', num: true, cell: (row) => duration(row.p95) },
    { key: 'own_average', label: 'Its own code per call', num: true, cell: (row) => duration(row.own_average) },
    { key: 'own', label: 'Its own code in total', num: true, cell: (row) => duration(row.own) },
    { key: 'busy', label: 'On a thread per call', num: true, cell: (row) => (row.count ? duration(row.busy / row.count) : '–') },
    { key: 'stalls', label: 'Times it blocked', num: true, cell: (row) => (row.stalls ? count(row.stalls) : h('span.muted', '0')) },
    { key: 'open', label: '', cell: (row) => h('a', { href: operationHref(row.kind, row.id) }, 'Slowest runs') },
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
      (signal) => searching(bar, (q) => get('/functions', { q }, signal)),
      (data) => {
        listed = data.functions.concat(data.handlers);
        fill(leadHost, lead(data));
        fill(
          functionsHost,
          dataTable({
            columns: functionColumns,
            rows: data.functions,
            empty: data.searched ? notice('No function matches the search', h('p', 'Change the search to see others.')) : notice('No functions of your own in this window', ...howTo()),
          }),
          data.summary.more
            ? h('p.table-foot.muted', `${plural(data.summary.more, 'more function')} ${data.searched ? 'match' : 'ran in this window'}. These are the ${count(data.functions.length)} that matter most.`)
            : null,
        );
        fill(
          handlersHost,
          dataTable({
            columns: handlerColumns,
            rows: data.handlers,
            empty: data.searched
              ? notice('No handler that stands out matches the search', h('p', 'Only the handlers whose own code is slow or keeps a thread are searched here.'))
              : notice('No handler stands out', h('p', `No route, job, command or task spent ${count(data.slow_ms)} ms or more per call in its own code, and none kept a thread for too long.`)),
          }),
          data.handlers.length ? h('div.panel-body', h('p.muted', 'To see inside a handler, name the parts you suspect:'), howTo().slice(1)) : null,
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
