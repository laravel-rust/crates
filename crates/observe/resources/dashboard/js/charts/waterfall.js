// A waterfall: every span of one execution on that execution's own clock.

import { h, fill, copyButton } from '../core/dom.js';
import { duration, percent } from '../core/format.js';
import { niceTicks } from '../core/scale.js';
import { KIND_COLORS, KIND_LABELS, answerLink, answeredBy, badge, facts, sql } from '../ui/parts.js';

/** Order spans parent-first by start time and note how deep each one sits. */
export function arrange(spans) {
  const children = new Map();
  for (const span of spans) {
    const key = span.parent ?? 'root';
    if (!children.has(key)) children.set(key, []);
    children.get(key).push(span);
  }
  for (const list of children.values()) list.sort((a, b) => a.start - b.start || a.id - b.id);
  const ordered = [];
  const visit = (span, depth) => {
    const kids = children.get(span.id) || [];
    const inside = kids.reduce((sum, kid) => sum + kid.duration, 0);
    ordered.push({ ...span, depth, own: Math.max(0, span.duration - inside), childCount: kids.length });
    for (const kid of kids) visit(kid, depth + 1);
  };
  const known = new Set(spans.map((span) => span.id));
  for (const span of spans) if (span.parent === null || span.parent === undefined || !known.has(span.parent)) if (!ordered.some((o) => o.id === span.id)) visit(span, 0);
  return ordered;
}

const HIDDEN_ATTRS = new Set(['db.query.text']);

/** Everything that is known about one span. */
export function spanDetail(span, total, blocking) {
  const statement = span.attrs && span.attrs['db.query.text'];
  const blocked = blocking && span.stall >= blocking;
  const rest = Object.entries(span.attrs || {}).filter(([key]) => !HIDDEN_ATTRS.has(key));
  return h(
    'div.wf-detail',
    facts([
      ['Kind', KIND_LABELS[span.kind] || span.kind],
      ['Started', `${duration(span.start)} into the execution`],
      ['Took', `${duration(span.duration)}, ${percent(total ? span.duration / total : 0)} of the whole`],
      span.childCount ? ['Own time', `${duration(span.own)} outside the ${span.childCount === 1 ? 'span' : `${span.childCount} spans`} it opened`] : null,
      span.busy ? ['On a thread', span.busy >= span.duration * 0.95 ? `${duration(span.busy)}, nearly all of its time.` : `${duration(span.busy)}. The rest of the time it was waiting.`] : null,
      span.stall ? ['Longest stretch', [blocked ? [badge('critical', 'Blocked'), ' '] : null, `${duration(span.stall)} of its own code on a thread without yielding`]] : null,
      ...rest.map(([key, value]) => [key, h('span.mono', String(value))]),
    ].filter(Boolean)),
    statement
      ? h('div', sql(statement), h('div', { style: { display: 'flex', 'align-items': 'center', 'justify-content': 'space-between', gap: '1rem', 'margin-top': '0.25rem' } }, h('span.muted', 'Values are replaced with ? before a statement is stored.'), copyButton(statement, 'Copy statement')))
      : null,
  );
}

/**
 * Build the waterfall for an execution.
 * `entry`: `{ duration, spans: [{ id, parent, kind, name, start, duration, failed, attrs }], logs: [{ offset, span }] }`.
 * `selected` is the id of the span whose details start open, as `selected()` of an earlier
 * waterfall of the same execution returns it.
 */
export function waterfall(entry, { selected = null } = {}) {
  const total = Math.max(1, entry.duration);
  // A stretch on a thread this long, in microseconds, held up the runtime.
  const blocking = (entry.blocking_ms || 0) * 1000;
  const spans = arrange(entry.spans);
  // The requests it made that another service answered, each with the span that made it.
  const answered = answeredBy(entry, spans, (entry.related || []).filter((other) => other.parent === entry.id));
  const logsBySpan = new Map();
  for (const log of entry.logs || []) {
    if (!logsBySpan.has(log.span)) logsBySpan.set(log.span, []);
    logsBySpan.get(log.span).push(log);
  }

  // Ticks on round durations, then the end of the execution itself.
  const round = niceTicks(total, 4).filter((value) => value < total * 0.93);
  const step = round.length > 1 ? (round[1] / total) * 100 : 25;
  const axis = h(
    'div.wf-axis',
    h('span', 'Span'),
    h('div.wf-ticks', round.map((value) => h('span.wf-tick.num', { style: { left: `${(value / total) * 100}%` } }, duration(value))), h('span.wf-tick.num', { dataset: { end: 'true' }, style: { left: '100%' } }, duration(total))),
    h('span.wf-dur', 'Took'),
  );

  // Round ticks that would run into each other, or into the end of the execution, are left
  // out, at whatever width the waterfall is shown.
  const ticksHost = axis.querySelector('.wf-ticks');
  const prune = new ResizeObserver(() => {
    const ticks = [...ticksHost.children];
    for (const tick of ticks) tick.hidden = false;
    const end = ticks[ticks.length - 1].getBoundingClientRect();
    let edge = -Infinity;
    for (const tick of ticks.slice(0, -1)) {
      const box = tick.getBoundingClientRect();
      tick.hidden = box.left < edge + 6 || box.right > end.left - 6;
      if (!tick.hidden) edge = box.right;
    }
  });
  prune.observe(ticksHost);

  const body = h('div');
  const rows = [];
  let open = null;

  for (const span of spans) {
    const color = KIND_COLORS[span.kind] || KIND_COLORS.other;
    // A span may start before the execution or end after it: its bar stays on the track.
    const left = Math.min(100, Math.max(0, (span.start / total) * 100));
    const width = Math.max(0, Math.min(100 - left, (span.duration / total) * 100));
    // At the very end there is no room for the bar's smallest width: it is set from the right.
    const place = left > 99 ? { right: '0', width: `${Math.max(0, 100 - left)}%` } : { left: `${left}%`, width: `${width}%` };
    const row = h(
      'button.wf-row',
      { type: 'button', 'aria-expanded': 'false' },
      h(
        'span.wf-name',
        { style: { 'padding-left': `${span.depth * 14}px` } },
        h('i.wf-kind', { style: { background: color } }),
        h('span', { title: span.name }, span.name),
        // A request another service answered says which one: its details lead there.
        answered.has(span.id) && answered.get(span.id).service !== entry.service ? h('span.tag', { title: `Answered by ${answered.get(span.id).service}` }, answered.get(span.id).service) : null,
        span.failed ? badge('critical', 'Failed') : null,
        blocking && span.stall >= blocking ? badge('critical', 'Blocked') : null,
      ),
      h(
        'span.wf-track',
        h('span.wf-bar', { dataset: { failed: String(Boolean(span.failed)) }, style: { ...place, background: color } }),
        (logsBySpan.get(span.id) || []).map((log) => h('span.wf-log', { title: `Log line at ${duration(log.offset)}`, style: { left: `min(calc(100% - 1px), ${Math.min(100, Math.max(0, (log.offset / total) * 100))}%)` } })),
      ),
      h('span.wf-dur.num', duration(span.duration)),
    );
    const slot = h('div', { hidden: true });
    const toggle = () => {
      const expand = row.getAttribute('aria-expanded') !== 'true';
      if (open && open.row !== row) {
        open.row.setAttribute('aria-expanded', 'false');
        open.slot.hidden = true;
      }
      row.setAttribute('aria-expanded', String(expand));
      slot.hidden = !expand;
      if (expand && !slot.firstChild) fill(slot, spanDetail(span, total, blocking), answerLink(answered.get(span.id), entry.service));
      open = expand ? { row, slot, id: span.id } : null;
    };
    row.addEventListener('click', toggle);
    body.appendChild(row);
    body.appendChild(slot);
    rows.push({ row, id: span.id });
    if (selected !== null && span.id === selected) toggle();
  }

  const kinds = [...new Set(spans.map((span) => span.kind))];
  const legend = h(
    'div.legend',
    kinds.map((kind) => h('span.legend-item', h('i.legend-rect', { style: { background: KIND_COLORS[kind] || KIND_COLORS.other } }), KIND_LABELS[kind] || kind)),
    (entry.logs || []).length ? h('span.legend-item', h('i', { style: { width: '1px', height: '0.75rem', background: 'var(--ink)' } }), 'Log line') : null,
  );

  return {
    node: h('div.wf', { style: { '--wf-step': `${step}%` } }, axis, body),
    legend,
    spans,
    /** The id of the span whose details are open, or null. */
    selected: () => (open ? open.id : null),
    /** Mark the spans among these as found and grey the rest. `null` shows them all as they are. */
    highlight(ids) {
      for (const { row, id } of rows) {
        row.dataset.found = String(Boolean(ids) && ids.has(id));
        row.dataset.dim = String(Boolean(ids) && !ids.has(id));
      }
    },
    destroy: () => prune.disconnect(),
  };
}
