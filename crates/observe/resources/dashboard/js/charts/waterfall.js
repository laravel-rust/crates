// A waterfall: every span of one execution on that execution's own clock.

import { h, fill, copyButton } from '../core/dom.js';
import { duration, percent } from '../core/format.js';
import { niceTicks } from '../core/scale.js';
import { KIND_COLORS, KIND_LABELS, badge, facts, sql } from '../ui/parts.js';

/** Order spans parent-first by start time and note how deep each one sits. */
function arrange(spans) {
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

function detail(span, total) {
  const statement = span.attrs && span.attrs['db.query.text'];
  const rest = Object.entries(span.attrs || {}).filter(([key]) => !HIDDEN_ATTRS.has(key));
  return h(
    'div.wf-detail',
    facts([
      ['Kind', KIND_LABELS[span.kind] || span.kind],
      ['Started', `${duration(span.start)} into the execution`],
      ['Took', `${duration(span.duration)}, ${percent(total ? span.duration / total : 0)} of the whole`],
      span.childCount ? ['Own time', `${duration(span.own)} outside the ${span.childCount === 1 ? 'span' : `${span.childCount} spans`} it opened`] : null,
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
 */
export function waterfall(entry) {
  const total = Math.max(1, entry.duration);
  const spans = arrange(entry.spans);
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

  const body = h('div');
  let open = null;

  for (const span of spans) {
    const color = KIND_COLORS[span.kind] || KIND_COLORS.other;
    const left = Math.min(100, (span.start / total) * 100);
    const width = Math.min(100 - left, (span.duration / total) * 100);
    const row = h(
      'button.wf-row',
      { type: 'button', 'aria-expanded': 'false' },
      h('span.wf-name', { style: { 'padding-left': `${span.depth * 14}px` } }, h('i.wf-kind', { style: { background: color } }), h('span', { title: span.name }, span.name), span.failed ? badge('critical', 'Failed') : null),
      h(
        'span.wf-track',
        h('span.wf-bar', { dataset: { failed: String(Boolean(span.failed)) }, style: { left: `${left}%`, width: `${width}%`, background: color } }),
        (logsBySpan.get(span.id) || []).map((log) => h('span.wf-log', { title: `Log line at ${duration(log.offset)}`, style: { left: `${Math.min(100, (log.offset / total) * 100)}%` } })),
      ),
      h('span.wf-dur.num', duration(span.duration)),
    );
    const slot = h('div', { hidden: true });
    row.addEventListener('click', () => {
      const expand = row.getAttribute('aria-expanded') !== 'true';
      if (open && open.row !== row) {
        open.row.setAttribute('aria-expanded', 'false');
        open.slot.hidden = true;
      }
      row.setAttribute('aria-expanded', String(expand));
      slot.hidden = !expand;
      if (expand && !slot.firstChild) fill(slot, detail(span, total));
      open = expand ? { row, slot } : null;
    });
    body.appendChild(row);
    body.appendChild(slot);
  }

  const kinds = [...new Set(spans.map((span) => span.kind))];
  const legend = h(
    'div.legend',
    kinds.map((kind) => h('span.legend-item', h('i.legend-rect', { style: { background: KIND_COLORS[kind] || KIND_COLORS.other } }), KIND_LABELS[kind] || kind)),
    (entry.logs || []).length ? h('span.legend-item', h('i', { style: { width: '1px', height: '0.75rem', background: 'var(--ink)' } }), 'Log line') : null,
  );

  return { node: h('div.wf', { style: { '--wf-step': `${step}%` } }, axis, body), legend, spans };
}
