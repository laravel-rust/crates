// The whole of one trace: every execution that was kept of it, from the first to the last,
// with a lifeline for each service it passed through and a line for each hand-over.

import { h, s, fill } from '../core/dom.js';
import { duration, methodAndName } from '../core/format.js';
import { entryHref } from '../ui/parts.js';

const GUTTER = 76;
const HEAD = 40;
const TOP = 8;
const ROW = 46;
const MIN_COLUMN = 148;

/** Who starts an execution of each kind, when nothing that was kept did. */
const ORIGINS = { request: 'Client', job: 'Queue', command: 'Console', schedule: 'Scheduler', tick: 'Runtime', background: 'Runtime', workflow: 'Workflow engine' };

/** What an execution is, before its name, when it is not a request. */
const KIND_WORDS = { job: 'Job', command: 'Command', schedule: 'Scheduled task', tick: 'Tick', background: 'Background task', workflow: 'Workflow' };

/** Cut a label to what fits in `width` pixels of 12px text, roughly. */
function fit(text, width) {
  const most = Math.max(6, Math.floor(width / 6.4));
  return text.length > most ? `${text.slice(0, most - 1)}…` : text;
}

/** What an execution is called on its line: what was asked for, or what ran. */
function said(execution) {
  const [method, name] = methodAndName(execution.method, execution.name);
  if (execution.kind === 'request') return `${method || ''} ${execution.path || name}`.trim();
  return `${KIND_WORDS[execution.kind] || 'Run'} ${name}`;
}

/**
 * Build the diagram of a trace.
 * `entry`: the execution the page is about, with `related`, the others on its trace.
 */
export function traceFlow(entry) {
  const executions = [entry, ...(entry.related || [])].sort((a, b) => a.started_at - b.started_at || (a.id < b.id ? -1 : 1));
  const known = new Map(executions.map((execution) => [execution.id, execution]));
  const lane = (execution) => `service:${execution.service || ''}`;
  const first = executions[0];

  // The lifelines: whoever started the first execution, then the services in the order
  // the trace reached them.
  const parties = [{ key: 'origin', label: ORIGINS[first.kind] || 'Caller', origin: true }];
  for (const execution of executions) {
    if (!parties.some((party) => party.key === lane(execution))) parties.push({ key: lane(execution), label: execution.service || 'Application' });
  }
  const column = (key) => parties.findIndex((party) => party.key === key);

  const rows = executions.map((execution) => {
    const from = execution.parent && known.has(execution.parent) ? known.get(execution.parent) : null;
    return { execution, from: from ? lane(from) : 'origin', to: lane(execution), at: execution.started_at - first.started_at, current: execution.id === entry.id };
  });

  const host = h('div.seq-scroll', { tabindex: '0', role: 'group', 'aria-label': 'Every execution of the trace, from top to bottom. The table below lists the same.' });
  let width = 0;

  function draw(available) {
    const each = Math.max(MIN_COLUMN, Math.floor((available - GUTTER) / parties.length));
    width = GUTTER + each * parties.length;
    const height = TOP + rows.length * ROW + 12;
    const center = (index) => GUTTER + each * index + each / 2;
    const head = s('svg', { class: 'seq seq-head', width, height: HEAD, viewBox: `0 0 ${width} ${HEAD}`, 'aria-hidden': 'true' });
    const svg = s('svg', { class: 'seq', width, height, viewBox: `0 0 ${width} ${height}` });

    svg.appendChild(
      s(
        'defs',
        s('marker', { id: 'flow-arrow', viewBox: '0 0 8 8', refX: '7.2', refY: '4', markerWidth: '7', markerHeight: '7', orient: 'auto-start-reverse' }, s('path', { d: 'M0.8 0.8L7.2 4L0.8 7.2', class: 'seq-arrowhead' })),
      ),
    );

    parties.forEach((party, index) => {
      const cx = center(index);
      svg.appendChild(s('line', { class: 'seq-life', x1: cx, x2: cx, y1: 0, y2: height - 4 }));
      head.appendChild(s('line', { class: 'seq-life', x1: cx, x2: cx, y1: 32, y2: HEAD }));
      head.appendChild(s('rect', { class: 'seq-party', x: cx - each / 2 + 8, y: 6, width: each - 16, height: 26, rx: 4 }));
      head.appendChild(s('rect', { x: cx - each / 2 + 8, y: 6, width: 4, height: 26, rx: 2, fill: party.origin ? 'var(--series-muted)' : 'var(--series-3)' }));
      const label = s('text', { class: 'seq-party-label', x: cx + 2, y: 23, 'text-anchor': 'middle' }, fit(party.label, (each - 36) * 0.84));
      label.appendChild(s('title', party.label));
      head.appendChild(label);
    });

    rows.forEach((row, index) => {
      const { execution } = row;
      const top = TOP + index * ROW;
      const mid = top + ROW / 2;
      const from = column(row.from);
      const to = column(row.to);
      const failed = Boolean(execution.failed);
      const label = said(execution);
      const outcome = execution.kind === 'request' && execution.status ? `${execution.status}, ` : failed ? 'failed, ' : '';
      const took = `${outcome}${duration(execution.duration)}`;
      // A job waits in the queue for its turn: its line is dashed, as a call's is whole.
      const queued = execution.kind !== 'request';
      const group = s('g', { class: 'seq-row', 'data-current': String(row.current) });

      if (row.current) group.appendChild(s('rect', { class: 'flow-current', x: 0, y: top + 2, width, height: ROW - 4, rx: 3 }));
      group.appendChild(s('rect', { class: 'seq-hit', x: 0, y: top, width, height: ROW }));
      group.appendChild(s('text', { class: 'seq-time', x: GUTTER - 10, y: mid + 4, 'text-anchor': 'end' }, index === 0 ? 'start' : `${row.at < 0 ? '−' : '+'}${duration(Math.abs(row.at) * 1000)}`));

      if (from === to) {
        // Handed on inside one service: a loop back to its own lifeline.
        const cx = center(from);
        // The loop and its name go to the side that has the room: the last lifeline has
        // none to its right.
        const toRight = width - cx - 38;
        const toLeft = cx - GUTTER - 38;
        const side = toRight < 190 && toLeft > toRight ? -1 : 1;
        const room = Math.max(side > 0 ? toRight : toLeft, 60);
        group.appendChild(s('path', { class: 'seq-line', d: `M${cx} ${mid - 8} h${22 * side} v14 h${-16 * side}`, 'marker-end': 'url(#flow-arrow)', 'stroke-dasharray': queued ? '5 4' : null, 'data-failed': String(failed), style: { '--kind': 'var(--ink-2)' } }));
        const text = s('text', { class: 'seq-label', x: cx + 30 * side, y: mid + 3, 'text-anchor': side > 0 ? 'start' : 'end' }, fit(label, room - took.length * 6.4 - 20));
        text.appendChild(s('title', label));
        text.appendChild(s('tspan', { class: 'seq-took', dx: 8, 'data-failed': String(failed) }, took));
        group.appendChild(text);
      } else {
        const x1 = center(from);
        const x2 = center(to);
        const left = Math.min(x1, x2);
        const span = Math.abs(x2 - x1);
        group.appendChild(
          s('line', {
            class: 'seq-line',
            x1: x1 + (x2 > x1 ? 1 : -1),
            x2: x2 + (x2 > x1 ? -2 : 2),
            y1: mid,
            y2: mid,
            'marker-end': 'url(#flow-arrow)',
            'stroke-dasharray': queued ? '5 4' : null,
            'data-failed': String(failed),
            style: { '--kind': 'var(--ink-2)' },
          }),
        );
        const text = s('text', { class: 'seq-label', x: left + 10, y: mid - 7 }, fit(label, span - 20));
        text.appendChild(s('title', label));
        group.appendChild(text);
        group.appendChild(s('text', { class: 'seq-took', x: left + span - 10, y: mid + 15, 'text-anchor': 'end', 'data-failed': String(failed) }, took));
      }

      if (row.current) {
        // The page is about this one already.
        group.appendChild(s('title', `${label}: the execution on this page`));
        svg.appendChild(group);
      } else {
        const anchor = s('a', { href: entryHref(execution), 'aria-label': `${label}, ${row.to === row.from ? 'inside' : 'to'} ${parties[to].label}, took ${took}` });
        anchor.appendChild(group);
        svg.appendChild(anchor);
      }
    });

    fill(host, head, svg);
  }

  const observer = new ResizeObserver((entries) => {
    const available = Math.floor(entries[0].contentRect.width);
    if (available > 0 && Math.abs(available - width) > 1) draw(available);
  });
  observer.observe(host);

  return {
    node: h('div.sequence.flow', host),
    /** How many services the trace passed through. */
    services: parties.length - 1,
    destroy: () => observer.disconnect(),
  };
}
