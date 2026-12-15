// A sequence diagram of one execution: who the application talked to, in the order it
// did, with one lifeline for the application and one for each thing it called.

import { h, s, fill } from '../core/dom.js';
import { duration, methodAndName, percent, plural } from '../core/format.js';
import { href } from '../core/router.js';
import { KIND_COLORS, KIND_LABELS, facts } from '../ui/parts.js';
import { arrange, spanDetail } from './waterfall.js';

const GUTTER = 76;
const HEAD = 40;
const TOP = 8;
const ROW = 46;
const MIN_COLUMN = 132;

/** Who starts an execution of each kind. */
const CALLERS = { request: 'Client', job: 'Queue', command: 'Console', schedule: 'Scheduler', tick: 'Runtime', background: 'Runtime', workflow: 'Workflow engine' };

const DATABASES = { sqlite: 'SQLite', postgresql: 'PostgreSQL', postgres: 'PostgreSQL', mysql: 'MySQL', mariadb: 'MariaDB' };

/** The lifeline a span's work happens on, when it is something other than the application's own code. */
function partyOf(span) {
  const attrs = span.attrs || {};
  switch (span.kind) {
    case 'query': {
      const system = String(attrs['db.system.name'] || '').toLowerCase();
      return { key: `db:${system}`, label: DATABASES[system] || 'Database', kind: 'query' };
    }
    case 'outgoing': {
      // An outgoing request is named by its method and its host.
      const parts = span.name.split(' ');
      const host = parts.length === 2 ? parts[1] : span.name;
      return { key: `host:${host}`, label: host, kind: 'outgoing' };
    }
    case 'cache':
      return { key: 'cache', label: 'Cache', kind: 'cache' };
    case 'redis':
      return { key: 'redis', label: 'Redis', kind: 'redis' };
    case 'mail':
      return { key: 'mail', label: 'Mail', kind: 'mail' };
    case 'sms':
      return { key: 'sms', label: 'SMS', kind: 'sms' };
    default:
      return null;
  }
}

/** Cut a label to what fits in `width` pixels of 12px text, roughly. */
function fit(text, width) {
  const most = Math.max(6, Math.floor(width / 6.4));
  return text.length > most ? `${text.slice(0, most - 1)}…` : text;
}

/**
 * The steps of an execution, in the order they started. Calls of the same thing that
 * follow each other without anything in between are one step that says how often it ran.
 */
function steps(spans) {
  const found = [];
  for (const span of spans.slice(1)) {
    const party = partyOf(span);
    const last = found[found.length - 1];
    if (last && last.kind === span.kind && last.name === span.name && last.depth === span.depth && (last.party ? last.party.key : null) === (party ? party.key : null)) {
      last.spans.push(span);
      last.total += span.duration;
      last.failed += span.failed ? 1 : 0;
      continue;
    }
    found.push({ kind: span.kind, name: span.name, depth: span.depth, party, spans: [span], total: span.duration, failed: span.failed ? 1 : 0, start: span.start });
  }
  return found;
}

function groupDetail(step, total) {
  return h(
    'div.wf-detail',
    facts([
      ['Kind', KIND_LABELS[step.kind] || step.kind],
      ['Ran', `${plural(step.spans.length, 'time')} in a row`],
      ['Started', `${duration(step.start)} into the execution`],
      ['Took', `${duration(step.total)} together, ${percent(total ? step.total / total : 0)} of the whole`],
      ['Each', `${duration(step.total / step.spans.length)} on average`],
      step.failed ? ['Failed', plural(step.failed, 'time')] : null,
    ].filter(Boolean)),
    h('p.muted', { style: { 'margin-top': '0.5rem' } }, 'The waterfall shows each of them on the execution\'s clock.'),
  );
}

/**
 * Build the sequence diagram of an execution.
 * `entry`: what the waterfall takes, with `related`, the other executions on its trace.
 */
export function sequence(entry, { selected = null } = {}) {
  const total = Math.max(1, entry.duration);
  const blocking = (entry.blocking_ms || 0) * 1000;
  const spans = arrange(entry.spans);
  const related = entry.related || [];
  const dispatcher = entry.parent ? related.find((other) => other.id === entry.parent) : null;
  const dispatched = related.filter((other) => other.parent === entry.id);
  const list = steps(spans);
  const [method, name] = methodAndName(entry.method, entry.name);

  // The lifelines: who started it, the application, then everything it called, in the
  // order it first called them.
  const parties = [
    { key: 'caller', label: dispatcher ? methodAndName(dispatcher.method, dispatcher.name)[1] : CALLERS[entry.kind] || 'Caller', kind: 'other' },
    { key: 'app', label: 'Application', kind: entry.kind },
  ];
  for (const step of list) if (step.party && !parties.some((party) => party.key === step.party.key)) parties.push(step.party);
  if (dispatched.length && !parties.some((party) => party.key === 'queue')) parties.push({ key: 'queue', label: 'Queue', kind: 'job' });
  const column = (key) => parties.findIndex((party) => party.key === key);

  const host = h('div.seq-scroll', { tabindex: '0', role: 'group', 'aria-label': 'What the execution called, from top to bottom' });
  const detailHost = h('div');
  let open = null;
  let rows = [];
  let width = 0;

  // Every row of the diagram: the call that started the execution, each step, what it
  // dispatched, and its answer.
  const messages = [
    { from: 'caller', to: 'app', label: entry.kind === 'request' ? `${method || ''} ${entry.path || name}`.trim() : name, at: 0, plain: true },
    ...list.map((step) => ({ step, from: 'app', to: step.party ? step.party.key : 'app', label: step.name, at: step.start })),
    ...dispatched.map((other) => ({ other, from: 'app', to: 'queue', label: `Dispatches ${methodAndName(other.method, other.name)[1]}`, at: null })),
    {
      from: 'app',
      to: 'caller',
      label: `${entry.kind === 'request' && entry.status ? entry.status : entry.failed ? 'Failed' : 'Finished'} after ${duration(entry.duration)}`,
      at: entry.duration,
      plain: true,
      back: true,
      failed: entry.failed,
    },
  ];

  function draw(available) {
    const each = Math.max(MIN_COLUMN, Math.floor((available - GUTTER) / parties.length));
    width = GUTTER + each * parties.length;
    const height = TOP + messages.length * ROW + 12;
    const center = (index) => GUTTER + each * index + each / 2;
    // The names of the lifelines are a drawing of their own, which stays in sight while
    // the steps under it scroll. A step says who it goes to, so a screen reader skips it.
    const head = s('svg', { class: 'seq seq-head', width, height: HEAD, viewBox: `0 0 ${width} ${HEAD}`, 'aria-hidden': 'true' });
    // No role of a picture: its steps are buttons, which a picture would hide from a screen reader.
    const svg = s('svg', { class: 'seq', width, height, viewBox: `0 0 ${width} ${height}` });

    svg.appendChild(
      s(
        'defs',
        s('marker', { id: 'seq-arrow', viewBox: '0 0 8 8', refX: '7.2', refY: '4', markerWidth: '7', markerHeight: '7', orient: 'auto-start-reverse' }, s('path', { d: 'M0.8 0.8L7.2 4L0.8 7.2', class: 'seq-arrowhead' })),
      ),
    );

    parties.forEach((party, index) => {
      const cx = center(index);
      svg.appendChild(s('line', { class: 'seq-life', x1: cx, x2: cx, y1: 0, y2: height - 4 }));
      head.appendChild(s('line', { class: 'seq-life', x1: cx, x2: cx, y1: 32, y2: HEAD }));
      head.appendChild(s('rect', { class: 'seq-party', x: cx - each / 2 + 8, y: 6, width: each - 16, height: 26, rx: 4 }));
      head.appendChild(s('rect', { x: cx - each / 2 + 8, y: 6, width: 4, height: 26, rx: 2, fill: KIND_COLORS[party.kind] || KIND_COLORS.other }));
      const label = s('text', { class: 'seq-party-label', x: cx + 2, y: 23, 'text-anchor': 'middle' }, fit(party.label, each - 36));
      label.appendChild(s('title', party.label));
      head.appendChild(label);
    });

    rows = messages.map((message, index) => {
      const top = TOP + index * ROW;
      // A call has its name over its line and what it took under it, so that neither is
      // in the other's way however short the line is.
      const mid = top + ROW / 2;
      const from = column(message.from);
      const to = column(message.to);
      const { step } = message;
      const many = step && step.spans.length > 1;
      const failed = step ? step.failed > 0 : Boolean(message.failed);
      // What it took, and that it failed, are said where the call is drawn.
      const took = step ? `${duration(step.total)}${many ? ' together' : ''}${failed ? (many ? `, ${step.failed} failed` : ', failed') : ''}` : '';
      const said = `${many ? `${step.spans.length}× ` : ''}${message.label}`;
      // A step opens what is known about it. What was dispatched is a link, drawn around
      // its row below; the call that started the execution and its answer are only read.
      const group = s(
        'g',
        step
          ? {
              class: 'seq-row',
              tabindex: '0',
              role: 'button',
              'aria-expanded': 'false',
              'aria-label': `${said}, ${message.to === 'app' ? 'in the application' : `to ${parties[column(message.to)].label}`}, ${duration(step.start)} in, took ${took}`,
            }
          : { class: 'seq-row' },
      );

      group.appendChild(s('rect', { class: 'seq-hit', x: 0, y: top, width, height: ROW }));
      if (message.at !== null) group.appendChild(s('text', { class: 'seq-time', x: GUTTER - 10, y: mid + 4, 'text-anchor': 'end' }, message.at === 0 ? 'start' : `+${duration(message.at)}`));

      if (from === to) {
        // The application's own code: a loop back to its own lifeline.
        const cx = center(from);
        const indent = step ? Math.min(3, Math.max(0, step.depth - 1)) * 10 : 0;
        group.appendChild(s('path', { class: 'seq-line', d: `M${cx} ${mid - 8} h${22 + indent} v14 h-${16 + indent}`, 'marker-end': 'url(#seq-arrow)', 'data-failed': String(failed), style: { '--kind': KIND_COLORS[step ? step.kind : 'other'] || KIND_COLORS.other } }));
        // Its name gives way to what it took, which is the shorter of the two.
        const room = Math.max(each * (parties.length - from) - 44 - indent, 80);
        const label = s('text', { class: 'seq-label', x: cx + 30 + indent, y: mid + 3 }, fit(said, room - took.length * 6.4 - 12));
        label.appendChild(s('title', said));
        if (took) label.appendChild(s('tspan', { class: 'seq-took', dx: 8, 'data-failed': String(failed) }, took));
        group.appendChild(label);
      } else {
        const x1 = center(from);
        const x2 = center(to);
        const left = Math.min(x1, x2);
        const span = Math.abs(x2 - x1);
        const color = step ? KIND_COLORS[step.kind] || KIND_COLORS.other : 'var(--ink-2)';
        group.appendChild(
          s('line', {
            class: 'seq-line',
            x1: x1 + (x2 > x1 ? 1 : -1),
            x2: x2 + (x2 > x1 ? -2 : 2),
            y1: mid,
            y2: mid,
            'marker-end': 'url(#seq-arrow)',
            'stroke-dasharray': message.back ? '5 4' : null,
            'data-failed': String(failed),
            style: { '--kind': color },
          }),
        );
        const label = s('text', { class: 'seq-label', x: left + 10, y: mid - 7 }, fit(said, span - 20));
        label.appendChild(s('title', said));
        group.appendChild(label);
        if (took) group.appendChild(s('text', { class: 'seq-took', x: left + span - 10, y: mid + 15, 'text-anchor': 'end', 'data-failed': String(failed) }, took));
      }

      if (message.other) {
        // What was dispatched has a trace page of its own.
        const anchor = s('a', { href: href(`/traces/${message.other.id}`) });
        anchor.appendChild(group);
        svg.appendChild(anchor);
      } else {
        svg.appendChild(group);
      }

      if (step) {
        const toggle = () => {
          const expand = group.getAttribute('aria-expanded') !== 'true';
          if (open && open.group) open.group.setAttribute('aria-expanded', 'false');
          group.setAttribute('aria-expanded', String(expand));
          open = expand ? { group, step } : null;
          carried = null;
          fill(detailHost, expand ? h('div.graph-detail', h('h3', said), many ? groupDetail(step, total) : spanDetail(step.spans[0], total, blocking)) : null);
        };
        group.addEventListener('click', toggle);
        group.addEventListener('keydown', (event) => {
          if (event.key === 'Enter' || event.key === ' ') {
            event.preventDefault();
            toggle();
          }
        });
        if (open && open.step === step) {
          group.setAttribute('aria-expanded', 'true');
          open.group = group;
        }
      }
      return { group, step, plain: Boolean(message.plain) };
    });

    fill(host, head, svg);
  }

  // The diagram fills the panel; when the panel is narrower than its lifelines need, it scrolls.
  let highlighted = null;
  const apply = () => {
    // The call that started the execution and its answer stand for the execution itself, span 0.
    for (const { group, step, plain } of rows) {
      const lit = Boolean(highlighted) && (plain ? highlighted.has(0) : Boolean(step) && step.spans.some((span) => highlighted.has(span.id)));
      group.dataset.found = String(lit);
      group.dataset.dim = String(Boolean(highlighted) && !lit);
    }
  };
  const observer = new ResizeObserver((entries) => {
    const available = Math.floor(entries[0].contentRect.width);
    if (available > 0 && Math.abs(available - width) > 1) {
      draw(available);
      apply();
    }
  });
  observer.observe(host);

  // The span that was selected in another view, as long as its step stays the open one.
  let carried = selected;
  if (selected !== null) {
    const step = list.find((item) => item.spans.some((span) => span.id === selected));
    if (step) {
      const many = step.spans.length > 1;
      open = { group: null, step };
      fill(detailHost, h('div.graph-detail', h('h3', many ? `${step.spans.length}× ${step.name}` : step.name), many ? groupDetail(step, total) : spanDetail(step.spans[0], total, blocking)));
    }
  }

  const kinds = [...new Set(list.map((step) => step.kind))];
  const legend = h(
    'div.legend',
    kinds.map((kind) => h('span.legend-item', h('i.legend-rect', { style: { background: KIND_COLORS[kind] || KIND_COLORS.other } }), KIND_LABELS[kind] || kind)),
  );

  return {
    node: h('div.sequence', host, detailHost),
    legend,
    spans,
    /** The id of a span of the step that is open: the one that came selected, or its first. */
    selected: () => (open ? (open.step.spans.some((span) => span.id === carried) ? carried : open.step.spans[0].id) : null),
    /** Mark every step that holds one of these spans as found and grey the rest. `null` shows them all as they are. */
    highlight(ids) {
      highlighted = ids;
      apply();
    },
    destroy: () => observer.disconnect(),
  };
}
