// Charts over time: stacked bars for counts, lines for durations.
//
// Marks follow fixed rules: bars at most 24px thick with a 2px gap and a rounded
// data end, 2px lines, hairline grid, and a hover layer that reads every series
// at the nearest time slot. Each chart has a table twin (see `seriesTable`).

import { h, s, fill, onWidth } from '../core/dom.js';
import { linear, niceTicks, timeTicks, timeLabel } from '../core/scale.js';
import { cursor } from '../core/state.js';
import { clock, dayTime } from '../core/format.js';
import { showTip, hideTip } from './tooltip.js';

const PAD = { top: 14, right: 4, bottom: 20, left: 4 };

function slotLabel(t, slotSeconds) {
  const end = t + slotSeconds * 1000;
  if (slotSeconds >= 86_400) return dayTime(t).split(',')[0];
  return `${dayTime(t)} to ${clock(end)}`;
}

/**
 * Draw the frame both chart kinds share: grid, baseline and time axis.
 * `ticks` is a list of `{ y, label }`. The returned `labels` group is appended
 * by the caller after its marks, so figures stay readable on top of them.
 */
function frame(svg, width, height, data, ticks) {
  const x0 = PAD.left;
  const x1 = width - PAD.right;
  const yBase = height - PAD.bottom;
  // The window begins and ends in the middle of a slot, and the figures come by whole
  // slots. The drawing spans the slots, so the first and the last bar are whole: a scale
  // from the window's own ends cut the bar of the minute that is passing at the edge.
  const slots = data.t && data.t.length ? data.t : null;
  const start = slots ? Math.min(data.from, slots[0]) : data.from;
  const end = slots ? Math.max(data.to, slots[slots.length - 1] + (data.slot || 0) * 1000) : data.to;
  const xScale = linear(start, end, x0, x1);
  const labels = s('g', { 'pointer-events': 'none' });

  for (const tick of ticks) {
    const y = Math.round(tick.y) + 0.5;
    if (y < yBase) svg.appendChild(s('line.gridline', { x1: x0, x2: x1, y1: y, y2: y }));
    if (tick.label) labels.appendChild(s('text', { x: x0 + 2, y: y - 4, 'paint-order': 'stroke', stroke: 'var(--surface)', 'stroke-width': 4, 'stroke-linejoin': 'round' }, tick.label));
  }
  svg.appendChild(s('line.baseline', { x1: x0, x2: x1, y1: yBase + 0.5, y2: yBase + 0.5 }));

  const { ticks: times, step } = timeTicks(data.from, data.to, Math.max(2, Math.floor(width / 110)));
  for (const tick of times) {
    const x = xScale(tick);
    if (x < x0 + 18 || x > x1 - 18) continue;
    svg.appendChild(s('text', { x, y: height - 5, 'text-anchor': 'middle' }, timeLabel(tick, step)));
  }
  return { x0, x1, yBase, xScale, labels };
}

/** 1, 2, 5, 10, 20, 50, ... at or below (`floor`) or at or above (`ceil`) a value. */
function ladder(value, direction) {
  const power = 10 ** Math.floor(Math.log10(value));
  const steps = [1, 2, 5, 10].map((m) => m * power);
  if (direction === 'floor') return [...steps].reverse().find((candidate) => candidate <= value * 1.0000001) || power;
  return steps.find((candidate) => candidate >= value * 0.9999999) || power * 10;
}

/**
 * A log scale for values that span more than a few multiples (a median beside
 * a slow tail), so both stay readable on one axis. The lowest tick sits on the
 * baseline and is labelled, because the baseline is not zero.
 */
function logAxis(min, max, yBase, yTop, format, unit = 1) {
  // The steps are round in the unit the figures are written in: memory counts in 1024s,
  // and steps that are round in bytes read "4.8 MB, 9.5 MB, 95.4 MB".
  const step = (value, direction) => ladder(value / unit, direction) * unit;
  const lo = step(min / 1.2, 'floor');
  const hi = step(max * 1.05, 'ceil');
  const y = (value) => yBase + ((Math.log(Math.max(value, lo)) - Math.log(lo)) / (Math.log(hi) - Math.log(lo))) * (yTop - yBase);
  let values = [];
  for (let v = lo; v <= hi * 1.0000001; v = step(v * 1.01, 'ceil')) values.push(v);
  if (values.length > 5) values = values.filter((v) => Math.abs(Math.log10(v / unit) - Math.round(Math.log10(v / unit))) < 1e-9 || v === lo);
  while (values.length > 5) values = values.filter((_, i) => i % 2 === 0);
  return { y, ticks: values.map((v) => ({ y: y(v), label: format(v) })) };
}

/** The index of the slot a pointer position is in. Slots count from the first one's start. */
function slotAt(data, xScale, offsetX) {
  const time = xScale.invert(offsetX);
  const index = Math.floor((time - data.t[0]) / (data.slot * 1000));
  return Math.min(data.t.length - 1, Math.max(0, index));
}

function base(container, options, describe) {
  const state = { data: null, width: 0, index: null, stop: null };
  const svg = s('svg', { role: 'img', tabindex: '0', height: options.height });
  const host = h('div.chart', svg);
  fill(container, host);

  function redraw() {
    if (!state.data || !state.width) return;
    svg.setAttribute('viewBox', `0 0 ${state.width} ${options.height}`);
    svg.setAttribute('aria-label', describe(state.data));
    fill(svg);
    state.draw(svg, state.width, options.height, state.data);
  }

  state.stop = onWidth(host, (width) => {
    state.width = width;
    redraw();
  });

  return { state, svg, host, redraw };
}

/**
 * Stacked bars over time.
 * `data`: `{ from, to, slot, t: [ms], series: [{ label, color, values: [n] }] }`.
 * `options`: `{ height, format }`.
 */
export function timeBars(container, options) {
  const opts = { height: 170, format: String, ...options };
  const chart = base(container, opts, (data) => `Bar chart over time: ${data.series.map((series) => series.label).join(', ')}. Use the arrow keys to read each bar.`);
  const { state, svg } = chart;
  let parts = null;

  function tipFor(index, clientX, clientY) {
    const data = state.data;
    const total = data.series.reduce((sum, series) => sum + (series.values[index] || 0), 0);
    showTip(clientX, clientY, {
      title: slotLabel(data.t[index], data.slot),
      rows: [
        ...data.series.map((series) => ({ color: series.color, label: series.label, value: opts.format(series.values[index] || 0) })).reverse(),
        ...(data.series.length > 1 ? [{ label: 'Total', value: opts.format(total) }] : []),
      ],
    });
  }

  function mark(index) {
    if (!parts) return;
    if (state.index !== null && parts.groups[state.index]) parts.groups[state.index].removeAttribute('data-hover');
    state.index = index;
    if (index === null) {
      parts.line.setAttribute('visibility', 'hidden');
      return;
    }
    if (parts.groups[index]) parts.groups[index].setAttribute('data-hover', 'true');
  }

  state.draw = (root, width, height, data) => {
    const totals = data.t.map((_, i) => data.series.reduce((sum, series) => sum + (series.values[i] || 0), 0));
    const yTicks = niceTicks(Math.max(1, ...totals), 3, true);
    const yScale = linear(0, yTicks[yTicks.length - 1], height - PAD.bottom, PAD.top);
    const { x0, x1, yBase, xScale, labels } = frame(root, width, height, data, yTicks.filter((tick) => tick > 0).map((tick) => ({ y: yScale(tick), label: opts.format(tick) })));

    const slotWidth = Math.abs(xScale(data.from + data.slot * 1000) - xScale(data.from));
    const barWidth = Math.max(1, Math.min(24, Math.floor(slotWidth) - 2));
    const radius = barWidth >= 6 ? Math.min(4, barWidth / 2) : 0;
    const groups = [];

    data.t.forEach((t, i) => {
      const group = s('g');
      const left = xScale(t) + (slotWidth - barWidth) / 2;
      let acc = 0;
      const live = data.series.filter((series) => (series.values[i] || 0) > 0);
      live.forEach((series, order) => {
        const value = series.values[i];
        const yTop = yScale(acc + value);
        const yBottom = yScale(acc);
        acc += value;
        const top = order === live.length - 1;
        // A 2px surface gap separates stacked segments when there is room for it.
        const gap = !top && yBottom - yTop >= 5 ? 2 : 0;
        const y = yTop + gap;
        const barHeight = Math.max(top ? 1 : 0, yBottom - y);
        if (barHeight <= 0) return;
        const r = top ? Math.min(radius, barHeight) : 0;
        const d = `M${left},${y + barHeight}V${y + r}a${r},${r} 0 0 1 ${r},${-r}h${barWidth - 2 * r}a${r},${r} 0 0 1 ${r},${r}V${y + barHeight}Z`;
        group.appendChild(s('path', { d, fill: series.color }));
      });
      groups.push(group);
      root.appendChild(group);
    });

    root.appendChild(labels);
    const line = s('line.cursor', { y1: PAD.top - 6, y2: yBase, visibility: 'hidden' });
    root.appendChild(line);
    parts = { groups, line, xScale, slotWidth };

    const hit = s('rect.hit', { x: x0, y: 0, width: Math.max(0, x1 - x0), height: yBase });
    hit.addEventListener('pointermove', (event) => {
      const box = svg.getBoundingClientRect();
      const index = slotAt(data, xScale, ((event.clientX - box.left) / box.width) * width);
      mark(index);
      cursor.set(data.t[index] + data.slot * 500);
      tipFor(index, event.clientX, event.clientY);
    });
    hit.addEventListener('pointerleave', () => {
      mark(null);
      cursor.set(null);
      hideTip();
    });
    root.appendChild(hit);
    placeCursor(cursor.get());
  };

  function placeCursor(time) {
    if (!parts || !state.data) return;
    if (time === null || time < state.data.from || time > state.data.to) {
      parts.line.setAttribute('visibility', 'hidden');
      return;
    }
    const x = Math.round(parts.xScale(time)) + 0.5;
    parts.line.setAttribute('x1', x);
    parts.line.setAttribute('x2', x);
    parts.line.setAttribute('visibility', 'visible');
  }

  const offCursor = cursor.subscribe(placeCursor);

  svg.addEventListener('keydown', (event) => {
    if (!state.data || !['ArrowLeft', 'ArrowRight', 'Escape'].includes(event.key)) return;
    event.preventDefault();
    if (event.key === 'Escape') {
      mark(null);
      cursor.set(null);
      hideTip();
      return;
    }
    const last = state.data.t.length - 1;
    const next = state.index === null ? last : Math.min(last, Math.max(0, state.index + (event.key === 'ArrowRight' ? 1 : -1)));
    mark(next);
    cursor.set(state.data.t[next] + state.data.slot * 500);
    const box = svg.getBoundingClientRect();
    tipFor(next, box.left + (parts.xScale(state.data.t[next]) / state.width) * box.width, box.top + 24);
  });
  svg.addEventListener('blur', () => {
    mark(null);
    hideTip();
  });

  return {
    update(data) {
      state.data = data;
      state.index = null;
      chart.redraw();
    },
    destroy() {
      state.stop();
      offCursor();
      hideTip();
    },
  };
}

/**
 * Lines over time, for durations and other measures that are not sums.
 * `data`: `{ from, to, slot, t: [ms], series: [{ label, color, values: [n | null] }] }`.
 * `options`: `{ height, format, ticks }` where `ticks(max)` returns y ticks.
 */
export function timeLines(container, options) {
  const opts = { height: 170, format: String, ticks: (max) => niceTicks(max, 3), ...options };
  const chart = base(container, opts, (data) => `Line chart over time: ${data.series.map((series) => series.label).join(', ')}. Use the arrow keys to read each point.`);
  const { state, svg } = chart;
  let parts = null;

  function tipFor(index, clientX, clientY) {
    const data = state.data;
    showTip(clientX, clientY, {
      title: slotLabel(data.t[index], data.slot),
      rows: data.series.map((series) => ({
        color: series.color,
        label: series.label,
        value: series.values[index] === null || series.values[index] === undefined ? 'no data' : opts.format(series.values[index]),
      })),
    });
  }

  function mark(index) {
    if (!parts) return;
    state.index = index;
    parts.dots.forEach((dot, i) => {
      const value = index === null ? null : state.data.series[i].values[index];
      if (value === null || value === undefined) {
        dot.setAttribute('visibility', 'hidden');
        return;
      }
      dot.setAttribute('cx', parts.xMid(index));
      dot.setAttribute('cy', parts.yScale(value));
      dot.setAttribute('visibility', 'visible');
    });
  }

  state.draw = (root, width, height, data) => {
    const present = data.series.flatMap((series) => series.values.filter((v) => v !== null && v !== undefined));
    const max = Math.max(1, ...present);
    const positive = present.filter((v) => v > 0);
    const min = positive.length ? Math.min(...positive) : 1;
    let yScale;
    let ticks;
    if (positive.length === present.length && max / min >= 8) {
      const axis = logAxis(min, max, height - PAD.bottom, PAD.top, opts.format, opts.unit ? opts.unit(max) : 1);
      yScale = axis.y;
      ticks = axis.ticks;
    } else {
      const yTicks = opts.ticks(max);
      yScale = linear(0, yTicks[yTicks.length - 1], height - PAD.bottom, PAD.top);
      ticks = yTicks.filter((tick) => tick > 0).map((tick) => ({ y: yScale(tick), label: opts.format(tick) }));
    }
    const { x0, x1, yBase, xScale, labels } = frame(root, width, height, data, ticks);
    const half = data.slot * 500;
    const xMid = (i) => xScale(data.t[i] + half);

    data.series.forEach((series, order) => {
      let d = '';
      let pen = false;
      let areaStart = null;
      let area = '';
      series.values.forEach((value, i) => {
        if (value === null || value === undefined) {
          if (pen && areaStart !== null) area += `V${yBase}H${xMid(areaStart)}Z`;
          pen = false;
          areaStart = null;
          return;
        }
        const point = `${xMid(i).toFixed(1)},${yScale(value).toFixed(1)}`;
        d += `${pen ? 'L' : 'M'}${point}`;
        area += `${pen ? 'L' : 'M'}${point}`;
        if (!pen) areaStart = i;
        pen = true;
        if (i === series.values.length - 1) area += `V${yBase}H${xMid(areaStart)}Z`;
      });
      if (order === 0 && data.series.length === 1) root.appendChild(s('path.area', { d: area, fill: series.color }));
      root.appendChild(s('path.line', { d, stroke: series.color }));
      // A lone point has no line to show it, so mark it.
      series.values.forEach((value, i) => {
        const alone = value !== null && value !== undefined && (series.values[i - 1] ?? null) === null && (series.values[i + 1] ?? null) === null;
        if (alone) root.appendChild(s('circle', { cx: xMid(i), cy: yScale(value), r: 2.5, fill: series.color }));
      });
    });

    root.appendChild(labels);
    const line = s('line.cursor', { y1: PAD.top - 6, y2: yBase, visibility: 'hidden' });
    root.appendChild(line);
    const dots = data.series.map((series) => {
      const dot = s('circle.dot', { r: 4, fill: series.color, visibility: 'hidden' });
      root.appendChild(dot);
      return dot;
    });
    parts = { dots, line, xScale, xMid, yScale };

    const hit = s('rect.hit', { x: x0, y: 0, width: Math.max(0, x1 - x0), height: yBase });
    hit.addEventListener('pointermove', (event) => {
      const box = svg.getBoundingClientRect();
      const index = slotAt(data, xScale, ((event.clientX - box.left) / box.width) * width);
      mark(index);
      cursor.set(data.t[index] + half);
      tipFor(index, event.clientX, event.clientY);
    });
    hit.addEventListener('pointerleave', () => {
      mark(null);
      cursor.set(null);
      hideTip();
    });
    root.appendChild(hit);
    placeCursor(cursor.get());
  };

  function placeCursor(time) {
    if (!parts || !state.data) return;
    if (time === null || time < state.data.from || time > state.data.to) {
      parts.line.setAttribute('visibility', 'hidden');
      return;
    }
    const x = Math.round(parts.xScale(time)) + 0.5;
    parts.line.setAttribute('x1', x);
    parts.line.setAttribute('x2', x);
    parts.line.setAttribute('visibility', 'visible');
  }

  const offCursor = cursor.subscribe(placeCursor);

  svg.addEventListener('keydown', (event) => {
    if (!state.data || !['ArrowLeft', 'ArrowRight', 'Escape'].includes(event.key)) return;
    event.preventDefault();
    if (event.key === 'Escape') {
      mark(null);
      cursor.set(null);
      hideTip();
      return;
    }
    const last = state.data.t.length - 1;
    const next = state.index === null ? last : Math.min(last, Math.max(0, state.index + (event.key === 'ArrowRight' ? 1 : -1)));
    mark(next);
    cursor.set(state.data.t[next] + state.data.slot * 500);
    const box = svg.getBoundingClientRect();
    tipFor(next, box.left + (parts.xMid(next) / state.width) * box.width, box.top + 24);
  });
  svg.addEventListener('blur', () => {
    mark(null);
    hideTip();
  });

  return {
    update(data) {
      state.data = data;
      state.index = null;
      chart.redraw();
    },
    destroy() {
      state.stop();
      offCursor();
      hideTip();
    },
  };
}

/** The legend for a chart: a swatch that mirrors the mark, the name, and optionally a figure. */
export function legend(series, mark = 'rect') {
  return h(
    'div.legend',
    series.map((item) =>
      h('span.legend-item', h(`i.legend-${mark}`, { style: { background: item.color } }), item.label, item.value !== undefined ? h('b.num', item.value) : null),
    ),
  );
}

/** The table twin of a time chart: one row per slot, one column per series. */
export function seriesTable(data, format) {
  const rows = data.t.map((t, i) => h('tr', h('td', slotLabel(t, data.slot)), data.series.map((series) => h('td.col-num.num', series.values[i] === null || series.values[i] === undefined ? '–' : format(series.values[i])))));
  return h(
    'div.table-wrap',
    { style: { 'max-height': '18rem', 'overflow-y': 'auto' } },
    h('table.table', h('thead', h('tr', h('th', { scope: 'col' }, 'Time'), data.series.map((series) => h('th.col-num', { scope: 'col' }, series.label)))), h('tbody', rows.reverse())),
  );
}

/** A small line with no axes, for table rows. */
export function spark(values, width = 72, height = 18) {
  const clean = values.map((v) => v || 0);
  const max = Math.max(1, ...clean);
  const x = linear(0, Math.max(1, clean.length - 1), 1, width - 1);
  const y = linear(0, max, height - 1.5, 1.5);
  const d = clean.map((v, i) => `${i ? 'L' : 'M'}${x(i).toFixed(1)},${y(v).toFixed(1)}`).join('');
  return s('svg.spark', { width, height, viewBox: `0 0 ${width} ${height}`, 'aria-hidden': 'true' }, s('path', { d }));
}
