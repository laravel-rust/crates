// The tape: the recorder's recent past, always in view above every page.
//
// It shows more time than the window the pages read (a day, a week or a month),
// with that window marked on it. Drag across the tape to look at another
// stretch of time, drag the window to move it, or drag its edges to resize it.

import { h, s, fill, on, onWidth } from '../core/dom.js';
import { get } from '../core/api.js';
import { linear, timeTicks, timeLabel } from '../core/scale.js';
import { count, clock, dayTime, plural } from '../core/format.js';
import { cursor, onRange, onRefresh, setWindow } from '../core/state.js';

const HEIGHT = 62;
const BARS = 44;
const TOP = 4;

function slotState(total, failed) {
  const share = total ? failed / total : 0;
  if (share >= 0.05) return 'critical';
  return share >= 0.01 ? 'warning' : null;
}

function contextWords(ms) {
  const hours = Math.round(ms / 3_600_000);
  if (hours <= 24) return `Last ${hours} hours`;
  return `Last ${Math.round(hours / 24)} days`;
}

export function tape(container) {
  const summary = h('span');
  const readout = h('span.num', { 'aria-live': 'off' });
  const svg = s('svg', { height: HEIGHT, role: 'group', 'aria-label': 'Recent activity. Drag to choose the time window.' });
  const plot = h('div.tape-plot', svg);
  fill(container, h('div.tape-head', summary, readout), plot);

  let data = null;
  let width = 0;
  let xScale = null;
  let drag = null;
  let cursorLine = null;
  let controller = null;

  function words() {
    if (!data) return;
    const total = data.count.reduce((a, b) => a + b, 0);
    const bad = data.t.filter((_, i) => slotState(data.count[i], data.failed[i]) === 'critical');
    const some = data.failed.reduce((a, b) => a + b, 0);
    let health = 'nothing failed';
    if (bad.length) health = `${plural(bad.length, 'interval')} with more than 5% failing, the latest at ${clock(bad[bad.length - 1])}`;
    else if (some) health = `${plural(some, 'failure')}, never more than 5% at once`;
    fill(summary, h('b', contextWords(data.to - data.from)), `: ${plural(total, data.noun || 'request')}, ${health}`);
  }

  function draw(windowOverride) {
    if (!data || !width) return;
    svg.setAttribute('viewBox', `0 0 ${width} ${HEIGHT}`);
    fill(svg);
    xScale = linear(data.from, data.to, 0, width);
    const slotMs = data.slot * 1000;
    const slotWidth = xScale(data.from + slotMs) - xScale(data.from);
    const barWidth = Math.max(1, Math.min(24, Math.floor(slotWidth) - 2));
    const max = Math.max(1, ...data.count);
    const base = TOP + BARS;

    data.t.forEach((t, i) => {
      const total = data.count[i];
      if (!total) return;
      const barHeight = Math.max(1.5, (total / max) * (BARS - 6));
      const state = slotState(total, data.failed[i]);
      // The first and the last interval reach past the ends of the tape: their bars stay on it.
      const x = Math.min(width - barWidth, Math.max(0, xScale(t) + (slotWidth - barWidth) / 2));
      svg.appendChild(s('rect.tape-bar', { x, y: base - barHeight, width: barWidth, height: barHeight, rx: barWidth >= 4 ? 1.5 : 0, 'data-state': state }));
      // A critical interval also carries a mark above its bar, so it does not rely on colour.
      if (state === 'critical') svg.appendChild(s('rect.tape-bar', { x: x + barWidth / 2 - 1.5, y: TOP - 2, width: 3, height: 3, transform: `rotate(45 ${x + barWidth / 2} ${TOP - 0.5})`, 'data-state': 'critical' }));
    });

    svg.appendChild(s('line.tape-base', { x1: 0, x2: width, y1: base + 0.5, y2: base + 0.5 }));
    const { ticks, step } = timeTicks(data.from, data.to, Math.max(2, Math.floor(width / 130)));
    for (const tick of ticks) {
      const x = xScale(tick);
      if (x < 20 || x > width - 20) continue;
      svg.appendChild(s('text', { x, y: HEIGHT - 3, 'text-anchor': 'middle' }, timeLabel(tick, step)));
    }

    const win = windowOverride || data.window;
    const left = Math.max(0, xScale(win.from));
    const right = Math.min(width, Math.max(left + 6, xScale(win.to)));
    svg.appendChild(s('rect.tape-veil', { x: 0, y: 0, width: left, height: base }));
    svg.appendChild(s('rect.tape-veil', { x: right, y: 0, width: Math.max(0, width - right), height: base }));
    svg.appendChild(s('rect.tape-select', { x: 0, y: 0, width, height: base, fill: 'transparent', 'data-role': 'select', style: { cursor: 'crosshair' } }));
    svg.appendChild(s('rect.tape-window', { x: left + 0.75, y: 0.75, width: Math.max(1, right - left - 1.5), height: base - 0.75, rx: 2 }));
    svg.appendChild(s('rect.tape-grab', { x: left + 4, y: 0, width: Math.max(0, right - left - 8), height: base, 'data-role': 'move' }));
    svg.appendChild(s('rect.tape-handle', { x: left - 1, y: base / 2 - 8, width: 4, height: 16, rx: 2, 'data-role': 'from' }));
    svg.appendChild(s('rect.tape-handle', { x: right - 3, y: base / 2 - 8, width: 4, height: 16, rx: 2, 'data-role': 'to' }));
    // Wider invisible handles, so the edges are easy to catch.
    svg.appendChild(s('rect', { x: left - 6, y: 0, width: 12, height: base, fill: 'transparent', 'data-role': 'from', style: { cursor: 'ew-resize' } }));
    svg.appendChild(s('rect', { x: right - 6, y: 0, width: 12, height: base, fill: 'transparent', 'data-role': 'to', style: { cursor: 'ew-resize' } }));

    cursorLine = s('line.tape-cursor', { y1: 0, y2: base, visibility: 'hidden' });
    svg.appendChild(cursorLine);
    placeCursor(cursor.get());
  }

  function placeCursor(time) {
    if (!cursorLine || !data) return;
    if (time === null || time < data.from || time > data.to) {
      cursorLine.setAttribute('visibility', 'hidden');
      return;
    }
    const x = Math.round(xScale(time)) + 0.5;
    cursorLine.setAttribute('x1', x);
    cursorLine.setAttribute('x2', x);
    cursorLine.setAttribute('visibility', 'visible');
  }

  function timeAt(event) {
    const box = svg.getBoundingClientRect();
    const x = ((event.clientX - box.left) / box.width) * width;
    return Math.min(data.to, Math.max(data.from, xScale.invert(x)));
  }

  function snap(time) {
    const slotMs = data.slot * 1000;
    return data.from + Math.round((time - data.from) / slotMs) * slotMs;
  }

  function hover(event) {
    if (!data || drag) return;
    const time = timeAt(event);
    const index = Math.min(data.t.length - 1, Math.max(0, Math.floor((time - data.t[0]) / (data.slot * 1000))));
    const start = data.t[index];
    const failed = data.failed[index];
    readout.textContent = `${dayTime(start)} to ${clock(start + data.slot * 1000)}: ${count(data.count[index])}${failed ? `, ${count(failed)} failed` : ''}`;
  }

  function dragged(event) {
    const time = timeAt(event);
    const slotMs = data.slot * 1000;
    let { from, to } = drag.start;
    if (drag.role === 'move') {
      const span = to - from;
      from = Math.min(data.to - span, Math.max(data.from, snap(from + (time - drag.anchor))));
      to = from + span;
    } else if (drag.role === 'from') {
      from = Math.min(to - slotMs, snap(time));
    } else if (drag.role === 'to') {
      to = Math.max(from + slotMs, snap(time));
    } else {
      from = snap(Math.min(drag.anchor, time));
      to = Math.max(from + slotMs, snap(Math.max(drag.anchor, time)));
    }
    drag.current = { from, to };
    drag.moved = drag.moved || Math.abs(time - drag.anchor) > slotMs / 3;
    readout.textContent = `${dayTime(from)} to ${dayTime(to)}`;
    draw(drag.current);
  }

  svg.addEventListener('pointerdown', (event) => {
    if (!data || event.button !== 0) return;
    const role = event.target.getAttribute('data-role');
    if (!role) return;
    svg.setPointerCapture(event.pointerId);
    drag = { role, anchor: timeAt(event), start: { ...data.window }, current: null, moved: false };
  });
  svg.addEventListener('pointermove', (event) => (drag ? dragged(event) : hover(event)));
  svg.addEventListener('pointerleave', () => {
    if (!drag) readout.textContent = '';
  });
  const finish = (event) => {
    if (!drag) return;
    svg.releasePointerCapture(event.pointerId);
    const done = drag;
    drag = null;
    readout.textContent = '';
    if (done.moved && done.current) {
      data.window = done.current;
      setWindow(done.current.from, done.current.to);
    } else if (done.role === 'select') {
      // A click without a drag centres the window on that moment.
      const span = data.window.to - data.window.from;
      const from = Math.min(data.to - span, Math.max(data.from, snap(done.anchor - span / 2)));
      data.window = { from, to: from + span };
      setWindow(from, from + span);
    } else {
      draw();
    }
  };
  svg.addEventListener('pointerup', finish);
  svg.addEventListener('pointercancel', finish);

  async function load() {
    if (drag) return;
    if (controller) controller.abort();
    controller = new AbortController();
    try {
      data = await get('/tape', {}, controller.signal);
      words();
      draw();
    } catch (error) {
      if (error.name !== 'AbortError' && !data) fill(summary, 'Recent activity is not available right now.');
    }
  }

  const stops = [onWidth(plot, (w) => ((width = w), draw())), onRange(load), onRefresh(load), cursor.subscribe(placeCursor), on(window, 'focus', load)];
  load();

  return {
    destroy() {
      for (const stop of stops) stop();
      if (controller) controller.abort();
    },
  };
}
