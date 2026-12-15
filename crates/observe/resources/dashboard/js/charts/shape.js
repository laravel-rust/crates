// Figures that are not time charts: a whole split into parts, ranked bars, and
// how durations are spread.

import { h, s, fill, onWidth } from '../core/dom.js';
import { linear, niceTicks } from '../core/scale.js';
import { count, duration, percent } from '../core/format.js';
import { showTip, hideTip } from './tooltip.js';

/** The ink of a label printed inside a fill: the `--on-…` token of a fill given as `var(--…)`. */
function labelInk(part) {
  const fallback = part.darkInk ? '#0b0b0b' : '#ffffff';
  const token = /^var\(--([\w-]+)\)$/.exec(part.color || '');
  return token ? `var(--on-${token[1]}, ${fallback})` : fallback;
}

/**
 * One whole split into parts, as a tall segmented bar with its legend.
 * `parts`: `[{ label, color, value, darkInk }]`. Parts at zero draw nothing.
 * Each block prints its share where it fits; the legend names the parts.
 */
export function segments(parts, format = duration) {
  const total = parts.reduce((sum, part) => sum + part.value, 0);
  const shown = parts.filter((part) => part.value > 0);
  if (!total) return h('p.muted', 'Nothing was recorded in this window.');
  const bar = h(
    'div',
    { role: 'img', 'aria-label': shown.map((part) => `${part.label} ${percent(part.value / total)}`).join(', '), style: { display: 'flex', gap: '2px', height: '28px' } },
    shown.map((part) => {
      const share = part.value / total;
      const block = h(
        'div',
        {
          tabindex: '0',
          style: {
            'flex-grow': String(part.value),
            'flex-basis': '0',
            'min-width': '3px',
            background: part.color,
            'border-radius': '4px',
            color: labelInk(part),
            'font-size': 'var(--fs-12)',
            'font-weight': '600',
            'line-height': '28px',
            'padding-left': share >= 0.09 ? '6px' : '0',
            overflow: 'hidden',
            'white-space': 'nowrap',
          },
        },
        share >= 0.09 ? percent(share) : null,
      );
      const tip = () => {
        const box = block.getBoundingClientRect();
        showTip(box.left + box.width / 2, box.top, { rows: [{ color: part.color, label: part.label, value: `${format(part.value)}, ${percent(share)}` }] });
      };
      block.addEventListener('pointerenter', tip);
      block.addEventListener('focus', tip);
      block.addEventListener('pointerleave', hideTip);
      block.addEventListener('blur', hideTip);
      return block;
    }),
  );
  const legend = h(
    'div.legend',
    { style: { 'margin-top': '0.625rem' } },
    shown.map((part) => h('span.legend-item', h('i.legend-rect', { style: { background: part.color } }), part.label, h('b.num', format(part.value)))),
  );
  return h('div', bar, legend);
}

/**
 * Ranked horizontal bars: one hue, largest first, the value at the end of each bar.
 * `rows`: `[{ label, href, value, note }]`.
 */
export function ranked(rows, format, color = 'var(--series-1)') {
  const max = Math.max(1, ...rows.map((row) => row.value));
  return h(
    'ol',
    { style: { display: 'grid', gap: '0.625rem' } },
    rows.map((row) =>
      h(
        'li',
        h(
          'div',
          { style: { display: 'flex', 'justify-content': 'space-between', gap: '1rem', 'align-items': 'baseline' } },
          row.href ? h('a', { href: row.href, style: { 'font-weight': '500', 'text-decoration': 'none', 'overflow-wrap': 'anywhere' } }, row.label) : h('span', row.label),
          h('span.num', { style: { 'white-space': 'nowrap' } }, format(row.value), row.note ? h('span.muted', ` ${row.note}`) : null),
        ),
        h('div', { 'aria-hidden': 'true', style: { height: '6px', 'margin-top': '0.25rem', background: 'var(--sunken)', 'border-radius': '0 4px 4px 0' } }, h('div', { style: { width: `${Math.max(1, (row.value / max) * 100)}%`, height: '100%', background: color, 'border-radius': '0 4px 4px 0' } })),
      ),
    ),
  );
}

/**
 * How durations are spread: columns per duration bucket, with the median and
 * the 95th percentile marked. `buckets`: `[[upperBoundUs, count], ...]` ascending.
 * `marks`: `[{ value, label }]`. `here` marks one duration (this execution).
 */
export function distribution(container, { height = 150 } = {}) {
  const svg = s('svg', { role: 'img', height });
  const host = h('div.chart', svg);
  fill(container, host);
  let width = 0;
  let input = null;

  function draw() {
    if (!input || !width) return;
    const { buckets, marks = [], here } = input;
    const live = buckets.filter(([, n]) => n > 0);
    svg.setAttribute('viewBox', `0 0 ${width} ${height}`);
    fill(svg);
    if (!live.length) return;
    const firstIndex = buckets.findIndex(([, n]) => n > 0);
    const lastIndex = buckets.length - 1 - [...buckets].reverse().findIndex(([, n]) => n > 0);
    const shown = buckets.slice(Math.max(0, firstIndex - 1), Math.min(buckets.length, lastIndex + 2));
    const top = 16;
    const base = height - 20;
    const slotWidth = (width - 8) / shown.length;
    const barWidth = Math.max(2, Math.min(24, Math.floor(slotWidth) - 2));
    const yTicks = niceTicks(Math.max(...shown.map(([, n]) => n)), 2, true);
    const y = linear(0, yTicks[yTicks.length - 1], base, top);
    svg.setAttribute('aria-label', `Spread of durations across ${shown.length} ranges. ${marks.map((mark) => `${mark.label} ${duration(mark.value)}`).join(', ')}.`);

    // The figures of the gridlines and the labels of the marks go in after the columns and
    // the marks' lines, each on a halo of the surface, as in the charts over time: a tall
    // first column covered the figures, and the line of one mark ran through the label of
    // the mark before it.
    const figures = s('g', { 'pointer-events': 'none' });
    const halo = { 'paint-order': 'stroke', stroke: 'var(--surface)', 'stroke-width': 4, 'stroke-linejoin': 'round' };
    for (const tick of yTicks.slice(1)) {
      const gy = Math.round(y(tick)) + 0.5;
      svg.appendChild(s('line.gridline', { x1: 4, x2: width - 4, y1: gy, y2: gy }));
      figures.appendChild(s('text', { x: 6, y: gy - 4, ...halo }, count(tick)));
    }
    // Where the figure of the top gridline ends: a mark's label on that line starts after it.
    const figureEnd = 6 + count(yTicks[yTicks.length - 1]).length * 6.5 + 8;
    svg.appendChild(s('line.baseline', { x1: 4, x2: width - 4, y1: base + 0.5, y2: base + 0.5 }));

    // Position of a duration along the buckets, interpolated on a log scale inside its bucket.
    const position = (value) => {
      for (let i = 0; i < shown.length; i += 1) {
        const upper = shown[i][0];
        const lower = i === 0 ? upper / 2.5 : shown[i - 1][0];
        if (value <= upper || i === shown.length - 1) {
          const inside = Math.min(1, Math.max(0, (Math.log(Math.max(value, lower)) - Math.log(lower)) / (Math.log(upper) - Math.log(lower) || 1)));
          return 4 + (i + inside) * slotWidth;
        }
      }
      return width - 4;
    };

    shown.forEach(([upper, n], i) => {
      const x = 4 + i * slotWidth + (slotWidth - barWidth) / 2;
      const lower = i === 0 ? 0 : shown[i - 1][0];
      if (n > 0) {
        const barHeight = Math.max(1.5, base - y(n));
        const r = Math.min(4, barWidth / 2, barHeight);
        const d = `M${x},${base}V${base - barHeight + r}a${r},${r} 0 0 1 ${r},${-r}h${barWidth - 2 * r}a${r},${r} 0 0 1 ${r},${r}V${base}Z`;
        const bar = s('path', { d, fill: 'var(--series-1)', tabindex: '0' });
        const tip = () => {
          const box = bar.getBoundingClientRect();
          showTip(box.left + box.width / 2, box.top, { title: `${duration(lower)} to ${duration(upper)}`, rows: [{ label: 'Executions', value: count(n) }] });
          bar.setAttribute('data-hover', 'true');
        };
        const untip = () => {
          hideTip();
          bar.removeAttribute('data-hover');
        };
        bar.addEventListener('pointerenter', tip);
        bar.addEventListener('focus', tip);
        bar.addEventListener('pointerleave', untip);
        bar.addEventListener('blur', untip);
        svg.appendChild(bar);
      }
      const every = Math.ceil(shown.length / Math.max(2, Math.floor(width / 70)));
      const last = i === shown.length - 1;
      // The last label ends at the chart's edge; one that would run into it, or out of the
      // chart on the left, is left out.
      const room = width - 4 - duration(shown[shown.length - 1][0]).length * 6 - 8;
      const text = duration(upper);
      const centre = 4 + (i + 1) * slotWidth;
      const half = (text.length * 6) / 2;
      const fits = last || (centre + half < room && centre - half >= 2);
      if ((i % every === 0 && fits) || last) svg.appendChild(s('text', { x: centre, y: height - 5, 'text-anchor': last ? 'end' : 'middle' }, text));
    });

    // Two rows for the marks' labels. The first also holds the figure of the top gridline.
    // A label goes beside its own line, after it or before it, where it stays inside the
    // chart, clear of the labels already there, and reaches over as few of the other marks'
    // lines as can be: none, wherever there is such a place. With no room beside its line on
    // either row it moves along the second.
    const rows = [{ y: top - 6, from: figureEnd }, { y: top + 9, from: 4 }];
    const sorted = [...marks].sort((a, b) => a.value - b.value);
    const lines = sorted.map((mark) => Math.round(position(mark.value)) + 0.5);
    const placed = [];
    const labels = [];
    sorted.forEach((mark, i) => {
      const x = lines[i];
      svg.appendChild(s('line', { x1: x, x2: x, y1: top - 4, y2: base, stroke: 'var(--ink)', 'stroke-width': 1 }));
      const text = `${mark.label} ${duration(mark.value)}`;
      const long = text.length * 5.6;
      let best = null;
      for (const start of [x + 5, x - 6 - long]) {
        for (const row of rows) {
          if (start < row.from || start + long > width - 4) continue;
          if (placed.some((other) => other.row === row && start < other.end + 6 && start + long > other.start - 6)) continue;
          const crossed = lines.filter((line, j) => j !== i && line > start - 3 && line < start + long + 3).length;
          if (!best || crossed < best.crossed) best = { row, start, crossed };
        }
      }
      if (!best) {
        const row = rows[1];
        const taken = Math.max(row.from - 6, ...placed.filter((other) => other.row === row).map((other) => other.end));
        best = { row, start: Math.min(taken + 6, Math.max(4, width - 4 - long)) };
      }
      placed.push({ row: best.row, start: best.start, end: best.start + long });
      labels.push({ start: best.start, y: best.row.y, long, text });
    });
    svg.appendChild(figures);
    // A label lies on a plate of the surface, as wide as its words: where two marks are
    // close, the label of the first reaches over the line of the second, and a halo around
    // the letters alone would let that line show through the space between the words.
    for (const label of labels) {
      const node = s('text', { x: label.start, y: label.y, style: { fill: 'var(--ink)', 'font-weight': '600' } }, label.text);
      figures.appendChild(node);
      const wide = (node.getComputedTextLength && node.getComputedTextLength()) || label.long;
      figures.insertBefore(s('rect.label-plate', { x: label.start - 3, y: label.y - 11, width: wide + 6, height: 15, rx: 2, fill: 'var(--surface)' }), node);
    }
    if (here !== undefined && here !== null) {
      const x = position(here);
      svg.appendChild(s('path', { d: `M${x - 5},${base + 2}L${x},${base - 6}L${x + 5},${base + 2}Z`, fill: 'var(--ink)', stroke: 'var(--surface)', 'stroke-width': 2 }));
    }
  }

  const stop = onWidth(host, (w) => {
    width = w;
    draw();
  });

  return {
    update(next) {
      input = next;
      draw();
    },
    destroy() {
      stop();
      hideTip();
    },
  };
}

/** The table twin of the distribution chart. */
export function distributionTable(buckets) {
  const total = buckets.reduce((sum, [, n]) => sum + n, 0) || 1;
  return h(
    'div.table-wrap',
    h(
      'table.table',
      h('thead', h('tr', h('th', { scope: 'col' }, 'Duration up to'), h('th.col-num', { scope: 'col' }, 'Executions'), h('th.col-num', { scope: 'col' }, 'Share'))),
      h('tbody', buckets.filter(([, n]) => n > 0).map(([upper, n]) => h('tr', h('td', duration(upper)), h('td.col-num.num', count(n)), h('td.col-num.num', percent(n / total))))),
    ),
  );
}
