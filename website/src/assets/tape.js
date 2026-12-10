// The tape on Observe's home page: a made-up day of a small shop, shown the
// way the dashboard shows the last 24 hours. Drag across it, or use the arrow
// keys, and the sentence and the figures under it read the window you chose.
//
// Durations are counted into fixed ranges and percentiles are read from them,
// which is how Observe itself does it. The build imports this module too, to
// write the first reading into the page, so it reads the same with or
// without JavaScript.

const BUCKET_MINUTES = 15;
export const BUCKETS = (24 * 60) / BUCKET_MINUTES;

// Fixed duration ranges, in milliseconds: under 0.2 ms, then growing by half
// each time, up to over a minute.
const EDGES = Array.from({ length: 33 }, (_, i) => 0.2 * 1.5 ** i);

// The shop's day: share of the busiest quarter hour's traffic, by hour.
const HOURLY = [0.18, 0.12, 0.09, 0.07, 0.07, 0.1, 0.2, 0.38, 0.55, 0.68, 0.76, 0.82, 0.9, 0.92, 0.88, 0.86, 0.88, 0.92, 0.98, 1, 0.95, 0.8, 0.55, 0.32];

// 13:30 to 14:15: the payment gateway times out.
const INCIDENT = new Set([54, 55, 56]);

function random(seed) {
  return () => {
    seed = (seed + 0x6d2b79f5) | 0;
    let t = Math.imul(seed ^ (seed >>> 15), 1 | seed);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

function rangeOf(ms) {
  let i = 0;
  while (i < EDGES.length && ms >= EDGES[i]) i++;
  return i;
}

export function sampleDay(seed = 20261211) {
  const rand = random(seed);
  const normal = () => Math.sqrt(-2 * Math.log(1 - rand())) * Math.cos(2 * Math.PI * rand());
  const day = [];

  for (let b = 0; b < BUCKETS; b++) {
    const hour = b / 4;
    const h0 = Math.floor(hour);
    const w = HOURLY[h0] + (HOURLY[(h0 + 1) % 24] - HOURLY[h0]) * (hour - h0);
    const total = Math.max(1, Math.round(640 * w * (1 + 0.09 * normal())));
    const incident = INCIDENT.has(b);

    const serverRate = incident ? 0.075 + 0.03 * rand() : b === 13 ? 0.03 : 0.0011;
    const server = Math.round(total * serverRate + (rand() < (total * serverRate) % 1 ? 1 : 0));
    const client = Math.round(total * (0.021 + 0.006 * rand()));

    const ranges = new Array(EDGES.length + 1).fill(0);
    const slowShare = incident ? 0.3 : 0.17;
    const slowMedian = incident ? 2400 : 95;
    for (let i = 0; i < total; i++) {
      const slow = rand() < slowShare;
      const ms = slow ? slowMedian * Math.exp(0.8 * normal()) : 5.2 * Math.exp(0.55 * normal());
      ranges[rangeOf(ms)]++;
    }

    day.push({ total, server, client, ranges });
  }

  return day;
}

function percentile(ranges, count, q) {
  const target = q * count;
  let seen = 0;
  for (let i = 0; i < ranges.length; i++) {
    if (seen + ranges[i] >= target && ranges[i] > 0) {
      const lo = i === 0 ? 0.1 : EDGES[i - 1];
      const hi = i < EDGES.length ? EDGES[i] : EDGES[EDGES.length - 1] * 1.5;
      const share = (target - seen) / ranges[i];
      return lo * (hi / lo) ** share;
    }
    seen += ranges[i];
  }
  return EDGES[EDGES.length - 1];
}

export function read(day, start, end) {
  const ranges = new Array(EDGES.length + 1).fill(0);
  let total = 0;
  let server = 0;
  let client = 0;
  for (let b = start; b < end; b++) {
    total += day[b].total;
    server += day[b].server;
    client += day[b].client;
    day[b].ranges.forEach((n, i) => (ranges[i] += n));
  }
  return {
    start,
    end,
    total,
    server,
    client,
    answered: total - server - client,
    median: percentile(ranges, total, 0.5),
    p95: percentile(ranges, total, 0.95),
    perMinute: total / ((end - start) * BUCKET_MINUTES),
  };
}

// ------------------------------------------------------------------ words

const count = (n) => Math.round(n).toLocaleString("en-US");
const counted = (n, one, many = `${one}s`) => `${count(n)} ${n === 1 ? one : many}`;

export function clock(bucket) {
  const minutes = bucket * BUCKET_MINUTES;
  return `${String(Math.floor(minutes / 60) % 24).padStart(2, "0")}:${String(minutes % 60).padStart(2, "0")}`;
}

// A duration as a number and a unit, so the figures can set the unit smaller.
export function duration(ms) {
  if (ms < 10) return [ms.toFixed(1), "ms"];
  if (ms < 1000) return [String(Math.round(ms)), "ms"];
  if (ms < 60000) return [(ms / 1000).toFixed(1), "s"];
  return [String(Math.round(ms / 60000)), "min"];
}

const spoken = (ms) => duration(ms).join(" ");

function span(r) {
  const length = r.end - r.start;
  if (r.end !== BUCKETS) return `between ${clock(r.start)} and ${clock(r.end)}`;
  if (length === 4) return "in the last hour";
  if (length % 4 === 0) return `in the last ${length / 4} hours`;
  return `in the last ${length * BUCKET_MINUTES} minutes`;
}

export function sentence(r) {
  const now = r.end === BUCKETS;
  const errors = counted(r.server, "server error");
  const rate = r.server / r.total;
  if (rate >= 0.05) {
    return `One request in ${Math.round(1 / rate)} ${now ? "is failing" : "failed"} ${span(r)}: ${errors}.`;
  }
  const answered = now ? "Requests are being answered" : "Requests were answered";
  return r.server === 0 ? `${answered}, with no server errors ${span(r)}.` : `${answered}, with ${errors} ${span(r)}.`;
}

export function detail(r) {
  const perMinute = r.perMinute >= 10 ? count(r.perMinute) : r.perMinute.toFixed(1);
  return `${count(r.total)} requests at ${perMinute} per minute. Half finished within ${spoken(r.median)} and 95% within ${spoken(r.p95)}.`;
}

export function summary(day) {
  const all = read(day, 0, BUCKETS);
  const worst = Math.max(...day.map((b) => b.server / b.total));
  return `<b>Last 24 hours</b>: ${count(all.total)} requests, ${count(all.server)} failures, never more than ${Math.ceil(worst * 100)}% at once`;
}

function figure(value, unit = "", under = "") {
  return `${value}${unit ? `<small>${unit}</small>` : ""}${under ? `<span class="under">${under}</span>` : ""}`;
}

export function figures(r) {
  const pct = (r.server / r.total) * 100;
  return {
    requests: figure(count(r.total)),
    errors: figure(pct < 10 ? pct.toFixed(1) : Math.round(pct), "%", `${count(r.server)} in this window`),
    median: figure(...duration(r.median)),
    p95: figure(...duration(r.p95)),
  };
}

export function legend(r) {
  return [
    ["", "Answered", r.answered],
    ["client", "Client errors (4xx)", r.client],
    ["server", "Server errors (5xx)", r.server],
  ]
    .map(([kind, label, n]) => `<li><span class="swatch ${kind}" aria-hidden="true"></span>${label} <b>${count(n)}</b></li>`)
    .join("");
}

export function hourlyRows(day) {
  let rows = "";
  for (let h = 0; h < 24; h++) {
    const r = read(day, h * 4, h * 4 + 4);
    rows += `<tr><td>${clock(h * 4)} to ${clock(h * 4 + 4)}</td><td>${count(r.total)}</td><td>${count(r.client)}</td><td>${count(r.server)}</td><td>${spoken(r.p95)}</td></tr>`;
  }
  return rows;
}

// The first reading, for the build to write into the page.
export const FIRST_WINDOW = [BUCKETS - 4, BUCKETS];

export function firstReading() {
  const day = sampleDay();
  const r = read(day, ...FIRST_WINDOW);
  return { day, r, summary: summary(day), sentence: sentence(r), detail: detail(r), figures: figures(r), legend: legend(r), rows: hourlyRows(day) };
}

// ---------------------------------------------------------------- browser

const SVG = "http://www.w3.org/2000/svg";

function el(name, attrs) {
  const node = document.createElementNS(SVG, name);
  for (const [k, v] of Object.entries(attrs)) node.setAttribute(k, v);
  return node;
}

function start() {
  const plot = document.getElementById("tape-plot");
  if (!plot) return;

  const day = sampleDay();
  const svg = plot.querySelector("svg");
  const tip = plot.querySelector(".tip");
  const buttons = [...document.querySelectorAll(".windows button")];
  const out = {
    sentence: document.getElementById("tape-sentence"),
    detail: document.getElementById("tape-detail"),
    legend: document.getElementById("tape-legend"),
    requests: document.getElementById("figure-requests"),
    errors: document.getElementById("figure-errors"),
    median: document.getElementById("figure-median"),
    p95: document.getElementById("figure-p95"),
  };

  let [from, to] = FIRST_WINDOW;
  let width = 0;
  let windowNode = null;
  const peak = Math.max(...day.map((b) => b.total));

  const layout = () => {
    const height = svg.clientHeight || 120;
    const slot = width / BUCKETS;
    const gap = slot > 6 ? 2 : 1;
    return { height, slot, gap, base: height - 20, top: 8 };
  };

  function drawBars() {
    width = plot.clientWidth;
    const { height, slot, gap, base, top } = layout();
    svg.setAttribute("viewBox", `0 0 ${width} ${height}`);
    svg.replaceChildren();

    const scale = (base - top) / peak;
    const w = Math.max(1, slot - gap);
    const rx = Math.min(1.5, w / 3);
    day.forEach((b, i) => {
      const x = i * slot + gap / 2;
      let y = base;
      const parts = [
        ["b-answered", b.total - b.server - b.client],
        ["b-client", b.client],
        ["b-server", b.server],
      ];
      for (const [cls, n] of parts) {
        if (n <= 0) continue;
        // A server error is never too small to see; the rest are drawn to scale.
        const h = cls === "b-server" ? Math.max(2, n * scale) : n * scale;
        if (h < 0.5) continue;
        y -= h;
        svg.append(el("rect", { class: cls, x, y, width: w, height: Math.max(1, h - (cls === "b-answered" ? 0 : 1)), rx }));
      }
    });

    svg.append(el("line", { class: "baseline", x1: 0, x2: width, y1: base + 0.5, y2: base + 0.5 }));
    const every = width < 520 ? 6 : 3;
    for (let h = 0; h <= 24; h += every) {
      const label = el("text", { class: "tick", x: Math.min(width, Math.max(0, h * 4 * slot)), y: height - 4, "text-anchor": h === 0 ? "start" : h === 24 ? "end" : "middle" });
      label.textContent = h === 24 ? "now" : clock(h * 4);
      svg.append(label);
    }

    windowNode = el("g", {});
    svg.append(windowNode);
    drawWindow();
  }

  function drawWindow() {
    const { slot, base } = layout();
    const x0 = from * slot;
    const x1 = to * slot;
    windowNode.replaceChildren(
      el("rect", { class: "window", x: x0 + 0.75, y: 1, width: Math.max(4, x1 - x0 - 1.5), height: base + 1, rx: 5 }),
      el("rect", { class: "handle", x: x0 - 1, y: base / 2 - 9, width: 4, height: 18, rx: 2 }),
      el("rect", { class: "handle", x: x1 - 3, y: base / 2 - 9, width: 4, height: 18, rx: 2 }),
    );
  }

  function update() {
    const r = read(day, from, to);
    out.sentence.textContent = sentence(r);
    out.detail.textContent = detail(r);
    out.legend.innerHTML = legend(r);
    const f = figures(r);
    for (const key of ["requests", "errors", "median", "p95"]) out[key].innerHTML = f[key];
    for (const b of buttons) b.setAttribute("aria-pressed", String(to === BUCKETS && to - from === Number(b.dataset.window)));
    plot.setAttribute("aria-label", `The tape, a sample day. The window runs from ${clock(from)} to ${to === BUCKETS ? "now" : clock(to)}.`);
    drawWindow();
  }

  function choose(a, b) {
    from = Math.max(0, Math.min(a, BUCKETS - 1));
    to = Math.min(BUCKETS, Math.max(b, from + 1));
    update();
  }

  const bucketAt = (event) => {
    const rect = plot.getBoundingClientRect();
    return Math.max(0, Math.min(BUCKETS - 1, Math.floor(((event.clientX - rect.left) / rect.width) * BUCKETS)));
  };

  let anchor = null;
  let moved = false;

  plot.addEventListener("pointerdown", (event) => {
    if (event.button !== 0) return;
    anchor = bucketAt(event);
    moved = false;
    plot.setPointerCapture(event.pointerId);
    tip.hidden = true;
  });

  plot.addEventListener("pointermove", (event) => {
    const at = bucketAt(event);
    if (anchor !== null) {
      if (at !== anchor) moved = true;
      if (moved) choose(Math.min(anchor, at), Math.max(anchor, at) + 1);
      return;
    }
    if (event.pointerType !== "mouse") return;
    const b = day[at];
    tip.innerHTML = `<b>${clock(at)} to ${clock(at + 1)}</b><br>${counted(b.total, "request")}, ${counted(b.server, "server error")}, ${counted(b.client, "client error")}`;
    tip.hidden = false;
    const x = (at + 0.5) * (width / BUCKETS);
    tip.style.left = `${Math.max(0, Math.min(width - tip.offsetWidth, x - tip.offsetWidth / 2))}px`;
    tip.style.top = `${-tip.offsetHeight - 6}px`;
  });

  const release = () => {
    if (anchor !== null && !moved) {
      const length = to - from;
      const begin = Math.max(0, Math.min(BUCKETS - length, anchor - Math.floor(length / 2)));
      choose(begin, begin + length);
    }
    anchor = null;
  };
  plot.addEventListener("pointerup", release);
  plot.addEventListener("pointercancel", () => (anchor = null));
  plot.addEventListener("pointerleave", () => (tip.hidden = true));

  plot.addEventListener("keydown", (event) => {
    const length = to - from;
    let handled = true;
    if (event.key === "ArrowLeft" && event.shiftKey) choose(from, to - 1);
    else if (event.key === "ArrowRight" && event.shiftKey) choose(from, to + 1);
    else if (event.key === "ArrowLeft") choose(Math.max(0, from - 1), Math.max(0, from - 1) + length);
    else if (event.key === "ArrowRight") choose(Math.min(BUCKETS - length, from + 1), Math.min(BUCKETS - length, from + 1) + length);
    else if (event.key === "Home") choose(0, length);
    else if (event.key === "End") choose(BUCKETS - length, BUCKETS);
    else handled = false;
    if (handled) event.preventDefault();
  });

  for (const b of buttons) {
    b.addEventListener("click", () => choose(BUCKETS - Number(b.dataset.window), BUCKETS));
  }

  new ResizeObserver(() => {
    if (plot.clientWidth !== width) drawBars();
  }).observe(plot);

  drawBars();
  update();
}

if (typeof document !== "undefined") start();
