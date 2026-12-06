// One tooltip for the whole dashboard. It lists every series at the hovered
// position, value first. Everything it shows is also in the chart's table view.

import { h, fill } from '../core/dom.js';

let node = null;

function ensure() {
  if (!node) {
    node = h('div.tip', { role: 'status', hidden: true });
    document.body.appendChild(node);
  }
  return node;
}

/**
 * Show the tooltip near a viewport point.
 * `rows` is a list of `{ color, label, value }`; `color` is any CSS colour or omitted.
 */
export function showTip(clientX, clientY, { title, rows = [], note }) {
  const tip = ensure();
  fill(
    tip,
    title ? h('div.tip-title', title) : null,
    rows.map((row) =>
      h('div.tip-row', h('i.tip-key', { style: { background: row.color || 'transparent' } }), h('span', row.label), h('b.num', row.value)),
    ),
    note ? h('div.tip-title', { style: { 'margin-top': '0.25rem', 'margin-bottom': '0' } }, note) : null,
  );
  tip.hidden = false;
  const box = tip.getBoundingClientRect();
  const gap = 14;
  let left = clientX + gap;
  if (left + box.width > window.innerWidth - 8) left = clientX - gap - box.width;
  let top = clientY - box.height - gap;
  if (top < 8) top = clientY + gap;
  tip.style.setProperty('left', `${Math.max(8, left)}px`);
  tip.style.setProperty('top', `${Math.max(8, top)}px`);
}

export function hideTip() {
  if (node) node.hidden = true;
}
