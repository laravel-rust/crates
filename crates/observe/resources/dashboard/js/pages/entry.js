// One execution: a single request, job run, command run or scheduled run,
// with everything it did laid out on its own clock.

import { h, fill, copyButton } from '../core/dom.js';
import { get } from '../core/api.js';
import { href, live } from '../core/router.js';
import { clockMillis, dayTime, duration, methodAndName } from '../core/format.js';
import { waterfall } from '../charts/waterfall.js';
import { KINDS, KIND_NOUNS, badge, facts, notice, outcomeBadge, panel } from '../ui/parts.js';
import { entriesTable } from './operation.js';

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

export function entry({ outlet, shell, params }) {
  shell.title([{ label: 'Traces', path: '/traces' }, { label: 'Loading' }]);

  let fall = null;
  let drawn = null;

  const stop = live(
    outlet,
    (signal) => get(`/entries/${encodeURIComponent(params.id)}`, {}, signal),
    (data) => {
      // An execution that has ended rarely changes. Drawing it again only when it did
      // leaves the reader's place, selection and open span alone.
      const text = JSON.stringify(data);
      if (text === drawn) return;
      drawn = text;
      const chosen = fall ? fall.selected() : null;
      if (fall) fall.destroy();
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
              ['User', data.user || 'Not signed in'],
              data.instance ? ['Instance', data.instance] : null,
              data.release ? ['Release', data.release] : null,
              ...threadFacts(data),
              ['Trace', h('span', h('span.mono', data.trace_id), ' ', copyButton(data.trace_id, 'Copy'))],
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

      fall = waterfall(data, { selected: chosen });
      const dropped = data.dropped_spans ? ` ${data.dropped_spans} more are counted in the figures but not listed.` : '';
      const timeline = h(
        'section.panel',
        h('div.panel-head', h('div', h('h2', 'What it did'), h('p', `${fall.spans.length - 1} spans. Select one to see its details.${dropped}`)), h('div.panel-tools', fall.legend)),
        h('div.panel-flush', fall.node),
      );

      const related = (data.related || []).length
        ? h('section.panel', h('div.panel-head', h('div', h('h2', 'On the same trace'), h('p', 'What started this, and what this started.'))), h('div.panel-flush', entriesTable(data.related)))
        : null;

      const logs = (data.logs || []).length
        ? h('section.panel', h('div.panel-head', h('h2', 'Log lines written during it')), h('div.panel-flush', data.logs.map((log) => logLine(log, data.started_at))))
        : panel({ title: 'Log lines written during it', body: notice('No log lines', h('p', 'Nothing was logged at the recorded level while this ran.')) });

      fill(outlet, summary, failure, timeline, related, logs);
    },
  );

  return {
    destroy() {
      stop();
      if (fall) fall.destroy();
    },
  };
}
