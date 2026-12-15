// A graph of one execution: what called what, with calls of the same thing from the
// same place drawn as one box that says how often it ran.

import { h, s, fill } from '../core/dom.js';
import { duration, methodAndName, percent, plural } from '../core/format.js';
import { KIND_COLORS, KIND_LABELS, KIND_NOUNS, answeredBy, badge, entryHref, facts, outcomeBadge } from '../ui/parts.js';
import { arrange, spanDetail } from './waterfall.js';

const NODE_H = 48;
const GAP_Y = 12;
const PAD = 16;
// How wide a box is and how far the next column stands from it. A phone gets narrower
// boxes, so that what an execution called shows beside it without scrolling.
let NODE_W = 232;
let GAP_X = 56;

/**
 * Fold the spans into a tree of boxes. The spans under one parent that share a kind and a
 * name become one box, and what they opened is folded the same way under it.
 */
function fold(spans) {
  const byParent = new Map();
  for (const span of spans) {
    const key = span.depth === 0 ? 'root' : span.parent;
    if (!byParent.has(key)) byParent.set(key, []);
    byParent.get(key).push(span);
  }

  const build = (members) => {
    const first = members[0];
    const node = {
      kind: first.kind,
      name: first.name,
      spans: members,
      total: members.reduce((sum, span) => sum + span.duration, 0),
      slowest: Math.max(...members.map((span) => span.duration)),
      failed: members.filter((span) => span.failed).length,
      stall: Math.max(...members.map((span) => span.stall || 0)),
      start: Math.min(...members.map((span) => span.start)),
      children: [],
    };
    const groups = new Map();
    for (const member of members) {
      for (const child of byParent.get(member.id) || []) {
        const key = `${child.kind}\n${child.name}`;
        if (!groups.has(key)) groups.set(key, []);
        groups.get(key).push(child);
      }
    }
    node.children = [...groups.values()].map(build).sort((a, b) => a.start - b.start);
    return node;
  };

  return (byParent.get('root') || []).map((root) => build([root]));
}

/** Give every box a column by its depth and a row by the leaves under it. */
function place(roots, startColumn) {
  const nodes = [];
  let row = 0;
  const visit = (node, column, parent) => {
    node.column = column;
    node.parentNode = parent;
    nodes.push(node);
    if (!node.children.length) {
      node.row = row;
      row += 1;
    } else {
      for (const child of node.children) visit(child, column + 1, node);
      node.row = (node.children[0].row + node.children[node.children.length - 1].row) / 2;
    }
  };
  for (const root of roots) visit(root, startColumn, null);
  return { nodes, rows: row };
}

const x = (column) => PAD + column * (NODE_W + GAP_X);
const y = (row) => PAD + row * (NODE_H + GAP_Y);

/** A line from the right of one box to the left of another. */
function link(from, to, { share = 0, dashed = false } = {}) {
  const x1 = x(from.column) + NODE_W;
  const y1 = y(from.row) + NODE_H / 2;
  const x2 = x(to.column);
  const y2 = y(to.row) + NODE_H / 2;
  const mid = (x1 + x2) / 2;
  return s('path', {
    class: 'graph-link',
    d: `M${x1} ${y1} C${mid} ${y1} ${mid} ${y2} ${x2} ${y2}`,
    // A wider line took a larger share of the execution's time.
    'stroke-width': (1.25 + Math.min(1, share) * 4.75).toFixed(2),
    'stroke-dasharray': dashed ? '4 4' : null,
  });
}

function groupDetail(node, total, blocking) {
  const [first] = node.spans;
  const statement = first.attrs && first.attrs['db.query.text'];
  const same = node.spans.every((span) => (span.attrs && span.attrs['db.query.text']) === statement);
  return h(
    'div.wf-detail',
    facts([
      ['Kind', KIND_LABELS[node.kind] || node.kind],
      ['Ran', `${plural(node.spans.length, 'time')} here`],
      ['Took', `${duration(node.total)} together, ${percent(total ? node.total / total : 0)} of the whole`],
      ['Each', `${duration(node.total / node.spans.length)} on average, ${duration(node.slowest)} at most`],
      node.failed ? ['Failed', plural(node.failed, 'time')] : null,
      blocking && node.stall >= blocking ? ['Longest stretch', [badge('critical', 'Blocked'), ` ${duration(node.stall)} on a thread without yielding`]] : null,
    ].filter(Boolean)),
    statement && same ? h('pre.code', statement) : null,
    h('p.muted', { style: { 'margin-top': '0.5rem' } }, 'The waterfall shows each of them on the execution\'s clock.'),
  );
}

/**
 * Build the graph of an execution.
 * `entry`: what the waterfall takes, with `related`, the other executions on its trace.
 * `selected` is the id of the span whose box starts selected.
 */
export function graph(entry, { selected = null } = {}) {
  const narrow = window.matchMedia('(max-width: 40rem)').matches;
  NODE_W = narrow ? 164 : 232;
  GAP_X = narrow ? 28 : 56;
  const total = Math.max(1, entry.duration);
  const blocking = (entry.blocking_ms || 0) * 1000;
  const spans = arrange(entry.spans);
  const related = entry.related || [];
  const dispatcher = entry.parent ? related.find((other) => other.id === entry.parent) : null;
  const dispatched = related.filter((other) => other.parent === entry.id);

  const roots = fold(spans);
  const { nodes, rows } = place(roots, dispatcher ? 1 : 0);
  const root = nodes[0];
  const depth = Math.max(...nodes.map((node) => node.column));

  // A request another service answered stands to the right of the box of the span that
  // made it: one box for what a box of one span led to. A box of several spans stands for
  // several requests, and is left as it is.
  const answered = answeredBy(entry, spans, dispatched);
  const others = [];
  const beside = new Set();
  for (const node of nodes) {
    const answer = node.spans.length === 1 ? answered.get(node.spans[0].id) : null;
    if (!answer || node.children.length) continue;
    others.push({ other: answer, column: node.column + 1, row: node.row, from: node });
    beside.add(answer.id);
  }
  // What else it handed on hangs off its first box, below everything it did itself.
  const below = dispatched.filter((other) => !beside.has(other.id));
  if (dispatcher && root) others.push({ other: dispatcher, column: 0, row: root.row, from: null });
  below.forEach((other, index) => others.push({ other, column: (root ? root.column : 0) + 1, row: rows + index, from: root }));

  const lastRow = Math.max(rows, rows + below.length) - 1;
  const lastColumn = Math.max(depth, ...others.map((item) => item.column));
  const width = x(lastColumn) + NODE_W + PAD;
  const height = y(Math.max(0, lastRow)) + NODE_H + PAD;

  const links = s('svg', { class: 'graph-links', width, height, viewBox: `0 0 ${width} ${height}`, 'aria-hidden': 'true' });
  for (const node of nodes) if (node.parentNode) links.appendChild(link(node.parentNode, node, { share: node.total / total }));
  for (const item of others) {
    if (item.from) links.appendChild(link(item.from, item, { dashed: true }));
    else if (root) links.appendChild(link(item, root, { dashed: true }));
  }

  const detailHost = h('div');
  const canvas = h('div.graph-canvas', { style: { width: `${width}px`, height: `${height}px` } }, links);
  let open = null;
  // The span that was selected in another view, as long as its box stays the open one.
  let carried = selected;

  const boxes = nodes.map((node) => {
    const color = KIND_COLORS[node.kind] || KIND_COLORS.other;
    const many = node.spans.length > 1;
    const blocked = blocking && node.stall >= blocking;
    const box = h(
      'button.graph-node',
      {
        type: 'button',
        'aria-expanded': 'false',
        title: node.name,
        style: { left: `${x(node.column)}px`, top: `${y(node.row)}px`, width: `${NODE_W}px`, height: `${NODE_H}px`, '--kind': color },
      },
      h('span.graph-name', many ? h('b.graph-count', `${node.spans.length}×`) : null, node.name),
      h(
        'span.graph-meta',
        h('span', `${duration(node.total)}${many ? ' together' : ''}`),
        h('span.muted', percent(node.total / total)),
        node.failed ? badge('critical', many ? `${node.failed} failed` : 'Failed') : null,
        blocked ? badge('critical', 'Blocked') : null,
      ),
    );
    const toggle = () => {
      const expand = box.getAttribute('aria-expanded') !== 'true';
      if (open) open.box.setAttribute('aria-expanded', 'false');
      box.setAttribute('aria-expanded', String(expand));
      open = expand ? { box, node } : null;
      fill(detailHost, expand ? h('div.graph-detail', h('h3', many ? `${node.spans.length}× ${node.name}` : node.name), many ? groupDetail(node, total, blocking) : spanDetail(node.spans[0], total, blocking)) : null);
    };
    box.addEventListener('click', () => {
      carried = null;
      toggle();
    });
    canvas.appendChild(box);
    if (selected !== null && node.spans.some((span) => span.id === selected)) toggle();
    return { box, node };
  });

  for (const { other, column, row, from } of others) {
    // A request is called, everything else is dispatched. What another service ran says so.
    const called = (from ? other.kind : entry.kind) === 'request';
    const away = other.service && entry.service && other.service !== entry.service;
    const name = methodAndName(other.method, other.name)[1];
    const did = from ? (called ? 'Called' : 'Dispatched') : called ? 'Called this' : 'Dispatched this';
    const told = from ? (called ? 'called from here' : 'dispatched from here') : called ? 'that called this' : 'that dispatched this';
    canvas.appendChild(
      h(
        'a.graph-node.graph-other',
        {
          href: entryHref(other),
          // The box is too small to say all of it.
          title: `${name}: ${(KIND_NOUNS[other.kind] || other.kind).toLowerCase()} ${away ? `of ${other.service} ` : ''}${told}, took ${duration(other.duration)}`,
          style: { left: `${x(column)}px`, top: `${y(row)}px`, width: `${NODE_W}px`, height: `${NODE_H}px`, '--kind': 'var(--ink-3)' },
        },
        h('span.graph-name', away ? [h('b.graph-count', other.service), name] : name),
        h('span.graph-meta', h('span', did), h('span.muted', duration(other.duration)), outcomeBadge(other)),
      ),
    );
  }

  const kinds = [...new Set(spans.map((span) => span.kind))];
  const legend = h(
    'div.legend',
    kinds.map((kind) => h('span.legend-item', h('i.legend-rect', { style: { background: KIND_COLORS[kind] || KIND_COLORS.other } }), KIND_LABELS[kind] || kind)),
  );

  const frame = h('div.graph-scroll', { tabindex: '0', role: 'group', 'aria-label': 'What called what, from left to right' }, canvas);
  // A graph taller or wider than its frame opens on the box that is selected, or else on
  // the execution itself, which stands halfway down everything it did.
  const placed = new ResizeObserver(() => {
    if (!frame.clientHeight) return;
    placed.disconnect();
    const target = open ? open.node : root;
    if (!target) return;
    frame.scrollTop = Math.max(0, y(target.row) + NODE_H / 2 - frame.clientHeight / 2);
    frame.scrollLeft = Math.max(0, x(target.column) + NODE_W + PAD - frame.clientWidth);
  });
  placed.observe(frame);

  return {
    node: h('div.graph', frame, detailHost),
    legend,
    spans,
    /** The id of a span of the box that is open: the one that came selected, or its first. */
    selected: () => (open ? (open.node.spans.some((span) => span.id === carried) ? carried : open.node.spans[0].id) : null),
    /** Mark every box that holds one of these spans as found and grey the rest. `null` shows them all as they are. */
    highlight(ids) {
      for (const { box, node } of boxes) {
        const found = Boolean(ids) && node.spans.some((span) => ids.has(span.id));
        box.dataset.found = String(found);
        box.dataset.dim = String(Boolean(ids) && !found);
      }
    },
    destroy: () => placed.disconnect(),
  };
}
