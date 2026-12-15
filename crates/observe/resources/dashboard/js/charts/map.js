// A map of the services a dashboard shows: one box for each, and a line from every service
// to each service it hands work to. Calls run from left to right.

import { h, s } from '../core/dom.js';
import { count, percent, plural } from '../core/format.js';
import { href } from '../core/router.js';
import { badge, failureState } from '../ui/parts.js';

const NODE_W = 232;
const NODE_H = 58;
const GAP_X = 104;
const GAP_Y = 18;
const PAD = 16;

/**
 * Give every service a column: one to the right of the last service that calls it. Calls
 * that would close a circle are drawn, and are no reason to move a box.
 */
function columns(names, calls) {
  const out = new Map(names.map((name) => [name, []]));
  const called = new Map(names.map((name) => [name, 0]));
  for (const call of calls) {
    if (!out.has(call.from) || !out.has(call.to) || call.from === call.to) continue;
    out.get(call.from).push(call.to);
    called.set(call.to, called.get(call.to) + 1);
  }

  // Walk from the services nobody calls. A call back to a service still being walked
  // closes a circle, and is left out of the layout.
  const forward = new Map(names.map((name) => [name, []]));
  const state = new Map();
  const walk = (name) => {
    state.set(name, 'open');
    for (const to of out.get(name)) {
      if (state.get(to) === 'open') continue;
      forward.get(name).push(to);
      if (!state.has(to)) walk(to);
    }
    state.set(name, 'done');
  };
  const order = [...names].sort((a, b) => called.get(a) - called.get(b) || a.localeCompare(b));
  for (const name of order) if (!state.has(name)) walk(name);

  // No circles are left, so this ends: a box moves right at most once per service before it.
  const column = new Map(names.map((name) => [name, 0]));
  for (let round = 0; round < names.length; round += 1) {
    let moved = false;
    for (const name of names) {
      for (const to of forward.get(name)) {
        if (column.get(to) < column.get(name) + 1) {
          column.set(to, column.get(name) + 1);
          moved = true;
        }
      }
    }
    if (!moved) break;
  }
  return column;
}

/**
 * Build the map.
 * `services`: the rows of the list of services. `calls`: `[{ from, to, kind, count, failed }]`.
 */
export function serviceMap(services, calls) {
  const names = services.map((service) => service.name);
  const column = columns(names, calls);
  const rows = new Map();
  const nextRow = new Map();
  for (const name of [...names].sort((a, b) => column.get(a) - column.get(b) || a.localeCompare(b))) {
    const at = column.get(name);
    rows.set(name, nextRow.get(at) || 0);
    nextRow.set(at, (nextRow.get(at) || 0) + 1);
  }
  const columnCount = Math.max(0, ...column.values()) + 1;
  const rowCount = Math.max(1, ...nextRow.values());
  const x = (name) => PAD + column.get(name) * (NODE_W + GAP_X);
  const y = (name) => PAD + rows.get(name) * (NODE_H + GAP_Y);
  const width = PAD * 2 + columnCount * NODE_W + (columnCount - 1) * GAP_X;
  // Calls that run back to the left pass under the boxes, and need the room.
  const back = calls.some((call) => column.has(call.from) && column.has(call.to) && column.get(call.to) <= column.get(call.from));
  const height = PAD * 2 + rowCount * NODE_H + (rowCount - 1) * GAP_Y + (back ? 36 : 0);

  const most = Math.max(1, ...calls.map((call) => call.count));
  const lines = s(
    'svg',
    { class: 'graph-links', width, height, viewBox: `0 0 ${width} ${height}`, 'aria-hidden': 'true' },
    // The arrowhead keeps its size whatever the width of its line.
    s('defs', s('marker', { id: 'map-arrow', viewBox: '0 0 10 10', refX: '8.5', refY: '5', markerWidth: '9', markerHeight: '9', markerUnits: 'userSpaceOnUse', orient: 'auto-start-reverse' }, s('path', { d: 'M1.5 1.5L8.5 5L1.5 8.5', class: 'map-arrowhead' }))),
  );

  const drawn = calls.filter((call) => column.has(call.from) && column.has(call.to) && call.from !== call.to);
  const isForward = (call) => column.get(call.to) > column.get(call.from);
  // Every line has a place of its own on the edge it leaves and on the edge it arrives at,
  // in the order of where it leads, so that lines of one box do not cross on their way.
  const port = (name, side, call) => {
    const same = drawn
      .filter((other) => isForward(other) && (side === 'out' ? other.from === name : other.to === name))
      .sort((a, b) => y(side === 'out' ? a.to : a.from) - y(side === 'out' ? b.to : b.from) || a.kind.localeCompare(b.kind));
    return y(name) + (NODE_H * (same.indexOf(call) + 1)) / (same.length + 1);
  };

  for (const call of drawn) {
    let d;
    let label;
    if (isForward(call)) {
      const x1 = x(call.from) + NODE_W;
      const y1 = port(call.from, 'out', call);
      const x2 = x(call.to) - 2;
      const y2 = port(call.to, 'in', call);
      const mid = (x1 + x2) / 2;
      d = `M${x1} ${y1} C${mid} ${y1} ${mid} ${y2} ${x2} ${y2}`;
      // How many, where the line comes in: every line ends in a place of its own. The
      // number sits beside the line's end, on the side the line does not come from: a
      // line that comes down into its box would run through a number above it.
      label = { x: x2 - 14, y: y1 < y2 - 1 ? y2 + 15 : y2 - 6, anchor: 'end' };
    } else {
      // Back to the left, or to a box in the same column: out of the bottom of one box,
      // under the boxes, and up into the bottom of the other.
      const x1 = x(call.from) + NODE_W * 0.35;
      const x2 = x(call.to) + NODE_W * 0.65;
      const y1 = y(call.from) + NODE_H;
      const y2 = y(call.to) + NODE_H + 2;
      const low = height - 10;
      d = `M${x1} ${y1} C${x1} ${low} ${x2} ${low} ${x2} ${y2}`;
      label = { x: (x1 + x2) / 2, y: low - 8, anchor: 'middle' };
    }
    const title = `${call.from} ${call.kind === 'job' ? 'dispatched' : 'made'} ${plural(call.count, call.kind === 'job' ? 'job' : 'request')} ${call.kind === 'job' ? 'that' : 'to'} ${call.to}${call.kind === 'job' ? ' ran' : ''}${call.failed ? `, ${call.failed} failed` : ''}`;
    const line = s('path', {
      class: 'graph-link map-link',
      d,
      // A wider line carried more of the calls that were seen.
      'stroke-width': (1.25 + (call.count / most) * 2.75).toFixed(2),
      // A job that one service dispatches for another to run is a dashed line.
      'stroke-dasharray': call.kind === 'job' ? '5 4' : null,
      'data-failed': String(call.failed > 0),
      'marker-end': 'url(#map-arrow)',
    });
    line.appendChild(s('title', title));
    lines.appendChild(line);
    lines.appendChild(s('text', { class: 'map-label', x: label.x, y: label.y, 'text-anchor': label.anchor }, count(call.count)));
  }

  const boxes = services.map((service) => {
    const share = service.requests.count ? service.requests.failed / service.requests.count : 0;
    const state = failureState(share);
    const silent = service.instances > 0 && service.up === 0;
    return h(
      'a.graph-node.map-node',
      {
        href: href('/', { service: service.name }),
        style: { left: `${x(service.name)}px`, top: `${y(service.name)}px`, width: `${NODE_W}px`, height: `${NODE_H}px` },
        title: `${service.name}: ${plural(service.requests.count, 'request')}, ${percent(share)} failed, ${service.up} of ${plural(service.instances, 'process', 'processes')} up`,
      },
      h('div.map-head', h('span.graph-name', service.name), silent ? badge('critical', 'Silent') : h('span.muted', `${service.up} of ${service.instances} up`)),
      h('div.graph-meta', h('span', plural(service.requests.count, 'request')), state === 'none' ? null : badge(state, `${percent(share)} failed`)),
    );
  });

  return h('div.graph-scroll', { tabindex: '0', role: 'group', 'aria-label': 'The services and who hands work to whom. The table below says the same.' }, h('div.graph-canvas', { style: { width: `${width}px`, height: `${height}px` } }, lines, boxes));
}
