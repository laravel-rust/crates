// One execution: a single request, job run, command run or scheduled run,
// with everything it did laid out on its own clock.

import { h, fill, icon, copyButton } from '../core/dom.js';
import { get } from '../core/api.js';
import { href, live, remember } from '../core/router.js';
import { clockMillis, dayTime, duration, methodAndName, plural } from '../core/format.js';
import { waterfall } from '../charts/waterfall.js';
import { graph } from '../charts/graph.js';
import { sequence } from '../charts/sequence.js';
import { traceFlow } from '../charts/flow.js';
import { KINDS, KIND_NOUNS, badge, facts, notice, outcomeBadge, panel } from '../ui/parts.js';
import { kqlTest, searchBar, tooLong } from '../ui/search.js';
import { config } from '../core/state.js';
import { entriesTable } from './operation.js';

/** The ways to look at what an execution did. */
const VIEWS = [
  { key: 'waterfall', label: 'Waterfall', icon: 'waterfall', make: waterfall, note: 'Every span on the execution\'s own clock. Select one to see its details.' },
  { key: 'graph', label: 'Graph', icon: 'graph', make: graph, note: 'What called what, from left to right. Calls of the same thing from the same place are one box.' },
  { key: 'sequence', label: 'Sequence', icon: 'sequence', make: sequence, note: 'What the application called, from top to bottom, with a lifeline for each thing it talked to.' },
];

const LEVEL_STATE = { ERROR: 'critical', WARN: 'warning' };

/** Plain names for the fields Laravel puts on its spans. */
const ATTR_LABELS = {
  'request.id': 'Request ID',
  'job.id': 'Job ID',
  connection: 'Connection',
  queue: 'Queue',
  attempt: 'Attempt',
  outcome: 'Outcome of the attempt',
  'workflow.run': 'Workflow run',
};

function comparison(entry) {
  const typical = entry.typical;
  if (!typical || !typical.p50) return null;
  const ratio = entry.duration / typical.p50;
  let verdict = 'about as long as usual';
  if (ratio >= 1.25) verdict = `${ratio >= 10 ? Math.round(ratio) : ratio.toFixed(1)} times the median`;
  else if (ratio <= 0.8) verdict = 'quicker than the median';
  const where = entry.duration > typical.p95 ? 'slower than 95% of its calls' : 'inside the usual range';
  return `${verdict}, ${where}. The median is ${duration(typical.p50)} and 95% finish within ${duration(typical.p95)}.`;
}

/** What the runtime saw: how long the execution was on a thread, and where it kept one. */
function threadFacts(entry) {
  const facts = [];
  if (entry.busy) facts.push(['On a thread', `${duration(entry.busy)} of ${duration(entry.duration)}`]);
  if (entry.stall) {
    const blocking = (entry.blocking_ms || 0) * 1000;
    const span = entry.stall_span ? (entry.spans || []).find((item) => item.id === entry.stall_span) : null;
    const where = span ? span.name : 'its own code';
    facts.push([
      'Longest stretch',
      [blocking && entry.stall >= blocking ? [badge('critical', 'Blocked'), ' '] : null, `${duration(entry.stall)} on a thread without yielding, in ${where}`],
    ]);
  }
  return facts;
}

/** A value of an execution as a link to the executions that share it. */
function also(field, value, title) {
  return h('a', { href: href('/traces', { q: kqlTest(field, value) }), title }, value);
}

/** Where the process that ran an execution runs: its pod, and what the pod is in. */
function placeFacts(place) {
  if (!place) return [];
  const around = [
    place.namespace ? ['namespace', place.namespace, 'Search the executions in this namespace'] : null,
    place.cluster ? ['cluster', place.cluster, 'Search the executions in this cluster'] : null,
    place.node ? ['node', place.node, 'Search the executions on this machine'] : null,
  ].filter(Boolean);
  if (!place.pod && !around.length) return [];
  return [
    [
      'Ran in',
      [
        place.pod ? also('pod', place.pod, 'Search the executions in this pod') : null,
        place.pod && place.container ? h('span.muted', ` (${place.container})`) : null,
        around.map(([field, value, title], index) => [index || place.pod ? ', ' : null, h('span.muted', `${field} `), also(field, value, title)]),
      ],
    ],
  ];
}

function logLine(log, startedAt) {
  const level = LEVEL_STATE[log.level] ? badge(LEVEL_STATE[log.level], log.level.toLowerCase()) : h('span.tag', log.level.toLowerCase());
  const fields = Object.entries(log.fields || {});
  return h(
    'div.log-line',
    h('span.num.muted', { title: `${duration(log.offset)} into the execution` }, clockMillis(startedAt + log.offset / 1000)),
    h('span', level),
    h('div', h('div.log-message', log.message), h('div.log-fields', log.target, fields.length ? `  ${fields.map(([key, value]) => `${key}=${typeof value === 'string' ? value : JSON.stringify(value)}`).join('  ')}` : '')),
  );
}

export function entry({ outlet, shell, params, query }) {
  shell.title([{ label: 'Traces', path: '/traces' }, { label: 'Loading' }]);

  let fall = null;
  let flow = null;
  let drawn = null;
  let latest = null;
  const state = {
    view: VIEWS.some((view) => view.key === query.get('view')) ? query.get('view') : 'waterfall',
    // What to find among the spans. It has a name of its own in the address: `q` is the
    // search of the list an execution is opened from.
    find: (query.get('find') || '').trim(),
  };
  // The spans the search found, or null while nothing is searched for.
  let found = null;
  const foundNote = h('span.search-note', { role: 'status' });
  const viewHost = h('div.panel-flush', { id: 'view-panel', role: 'tabpanel' });
  const legendHost = h('div');
  const noteHost = h('p');
  const tabs = h('div.tabs.tabs-inline', { role: 'tablist', 'aria-label': 'How to look at what it did' });
  const spansPath = `/entries/${encodeURIComponent(params.id)}/spans`;
  // Only the answer to the search that was asked for last counts.
  let asked = 0;

  /** Mark the spans a search finds, in whichever view is shown. */
  async function find(q) {
    asked += 1;
    const mine = asked;
    if (!q) {
      bar.read('');
      found = null;
      foundNote.textContent = '';
      if (fall) fall.highlight(null);
      return;
    }
    const long = tooLong(q);
    if (long) {
      bar.fail(long, q);
      return;
    }
    try {
      const data = await get(spansPath, { q });
      if (mine !== asked) return;
      bar.read(q);
      found = new Set(data.matched || []);
      // The execution itself heads its spans, and is counted apart from them.
      const inner = found.size - (found.has(0) ? 1 : 0);
      const spans = plural(data.of - 1, 'span');
      if (!found.size) foundNote.textContent = `None of the ${spans} matches.`;
      else if (!inner) foundNote.textContent = `The execution itself matches; none of its ${spans} does.`;
      else foundNote.textContent = `${inner} of ${spans} ${inner === 1 ? 'matches' : 'match'}${found.has(0) ? ', and so does the execution itself' : ''}. What matches is highlighted, the rest is grey.`;
      if (fall) fall.highlight(found);
    } catch (error) {
      if (mine !== asked) return;
      if (error.status === 422 && error.body && error.body.error) {
        // What the search before it found stays marked, and the bar says so.
        bar.fail(error, q);
        return;
      }
      foundNote.textContent = error.status ? error.message : 'The server did not answer. Try the search again.';
    }
  }

  // The bar is built once and outlives every redraw, so that what is typed in it stays.
  const bar = searchBar({
    list: 'spans',
    value: state.find,
    placeholder: 'Find spans, for example kind: query and duration > 10ms',
    onSearch: (q) => {
      state.find = q;
      remember({ find: bar.forAddress() });
      find(q);
    },
  });

  /** Change to another view of the same execution, with the span that was selected. */
  function pick(key) {
    if (key === state.view) return;
    const kept = fall ? fall.selected() : null;
    state.view = key;
    remember({ view: key === 'waterfall' ? null : key });
    show(kept);
  }

  /** Draw what the execution did in the view that is chosen, keeping the span that was selected. */
  function show(chosen) {
    if (fall) fall.destroy();
    const view = VIEWS.find((item) => item.key === state.view);
    // The tabs are drawn again: a reader who moves between them with the arrows stays on them.
    const held = tabs.contains(document.activeElement);
    fill(
      tabs,
      VIEWS.map((item, index) =>
        h(
          'button',
          {
            type: 'button',
            role: 'tab',
            id: `view-tab-${item.key}`,
            'aria-selected': String(item.key === state.view),
            'aria-controls': 'view-panel',
            // One stop for the Tab key; the arrows move between the views.
            tabindex: item.key === state.view ? '0' : '-1',
            onclick: () => pick(item.key),
            onkeydown: (event) => {
              const to = { ArrowRight: index + 1, ArrowLeft: index - 1, Home: 0, End: VIEWS.length - 1 }[event.key];
              if (to === undefined) return;
              event.preventDefault();
              pick(VIEWS[(to + VIEWS.length) % VIEWS.length].key);
            },
          },
          icon(item.icon),
          item.label,
        ),
      ),
    );
    if (held) tabs.querySelector('[aria-selected="true"]').focus();
    viewHost.setAttribute('aria-labelledby', `view-tab-${state.view}`);
    fall = view.make(latest, { selected: chosen });
    const dropped = latest.dropped_spans ? ` ${latest.dropped_spans} more are counted in the figures but not listed.` : '';
    noteHost.textContent = `${plural(fall.spans.length - 1, 'span')}. ${view.note}${dropped}`;
    fill(legendHost, fall.legend);
    fill(viewHost, fall.node);
    fall.highlight(found);
  }

  const stop = live(
    outlet,
    (signal) => get(`/entries/${encodeURIComponent(params.id)}`, {}, signal),
    (data) => {
      // An execution that has ended rarely changes. Drawing it again only when it did
      // leaves the reader's place, selection and open span alone.
      const text = JSON.stringify(data);
      if (text === drawn) return;
      // The search the address came with, the first time; after that the one that is shown,
      // looked up again among the spans as they are now.
      const sought = drawn === null ? state.find : bar.shown();
      drawn = text;
      const chosen = fall ? fall.selected() : null;
      latest = data;
      const meta = KINDS[data.kind] || KINDS.request;
      shell.title([
        { label: meta.title, path: meta.path },
        { label: methodAndName(data.method, data.name)[1], path: `${meta.path}/${data.operation_id}` },
        { label: dayTime(data.started_at, true) },
      ]);

      const compare = comparison(data);
      const summary = panel({
        body: [
          h('p.lead', { style: { 'font-size': 'var(--fs-18)' } }, `${KIND_NOUNS[data.kind] || 'Execution'} ${data.failed ? 'failed' : 'finished'} after ${duration(data.duration)}`, compare ? `, ${compare.split('. ')[0]}.` : '.'),
          compare ? h('p.lead-note', compare.split('. ').slice(1).join('. ')) : null,
          h(
            'div',
            { style: { 'margin-top': '0.875rem' } },
            facts([
              ['Outcome', outcomeBadge(data)],
              ['Started', dayTime(data.started_at, true)],
              data.path ? ['Path', h('span.mono', data.path)] : null,
              // What else this user did, what else ran there, what else that release ran: a search away.
              ['User', data.user ? also('user', data.user, 'Search the executions of this user') : 'Not signed in'],
              config.others && data.service ? ['Service', data.service] : null,
              data.instance ? ['Instance', also('instance', data.instance, 'Search the executions on this instance')] : null,
              ...placeFacts(data.place),
              data.release ? ['Release', also('release', data.release, 'Search the executions of this release')] : null,
              ...threadFacts(data),
              ['Trace', h('span', h('span.mono', also('trace', data.trace_id, 'Search every execution on this trace')), ' ', copyButton(data.trace_id, 'Copy'))],
              ...Object.entries(data.attrs || {})
                .filter(([key]) => key !== 'context')
                .map(([key, value]) => [ATTR_LABELS[`${data.kind}.${key}`] || ATTR_LABELS[key] || key, h('span.mono', typeof value === 'string' ? value : JSON.stringify(value))]),
              ...Object.entries((data.attrs && data.attrs.context) || {}).map(([key, value]) => [`Context: ${key}`, h('span.mono', typeof value === 'string' ? value : JSON.stringify(value))]),
            ].filter(Boolean)),
          ),
        ],
      });

      const failure = data.error
        ? panel({
            title: 'What went wrong',
            tools: h('a.btn', { href: href(`/errors/${data.error.id}`) }, 'See every occurrence'),
            body: [h('div', badge('critical', data.error.type)), h('p', { style: { 'margin-top': '0.5rem', 'font-size': 'var(--fs-15)' } }, data.error.message), data.error.location ? h('p.muted.mono', { style: { 'margin-top': '0.25rem' } }, data.error.location) : null],
          })
        : null;

      show(chosen);
      const timeline = h(
        'section.panel',
        h('div.panel-head', h('div', h('h2', 'What it did'), noteHost), h('div.panel-tools', tabs)),
        h('div.panel-body.entry-find', bar.node, h('div.entry-find-row', legendHost, foundNote)),
        viewHost,
      );

      // A trace that passed through other services says which service ran each part.
      const elsewhere = (data.related || []).some((other) => other.service && other.service !== data.service);
      if (flow) flow.destroy();
      flow = (data.related || []).length ? traceFlow(data) : null;
      const related = flow
        ? h(
            'section.panel',
            h(
              'div.panel-head',
              h(
                'div',
                h('h2', 'On the same trace'),
                h(
                  'p',
                  elsewhere
                    ? `Every execution that was kept of this trace, across the ${flow.services} services it passed through. A whole line is a request, a dashed one work that waited in a queue.`
                    : 'Every execution that was kept of this trace: what started this, and what this started.',
                  data.related_cut ? ' The first 200 are shown.' : '',
                  elsewhere ? ' Each service reads its own clock, so times a few milliseconds apart may be out of order.' : '',
                ),
              ),
            ),
            h('div.panel-flush', flow.node, entriesTable(data.related, undefined, { services: elsewhere })),
          )
        : null;

      const logs = (data.logs || []).length
        ? h('section.panel', h('div.panel-head', h('h2', 'Log lines written during it')), h('div.panel-flush', data.logs.map((log) => logLine(log, data.started_at))))
        : panel({ title: 'Log lines written during it', body: notice('No log lines', h('p', 'Nothing was logged at the recorded level while this ran.')) });

      fill(outlet, summary, failure, timeline, related, logs);
      if (sought) find(sought);
    },
  );

  return {
    destroy() {
      stop();
      if (fall) fall.destroy();
      if (flow) flow.destroy();
    },
  };
}
