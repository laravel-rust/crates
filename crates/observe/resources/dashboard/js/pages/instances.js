// The processes of a service: where each runs, whether it is up, what it ran, and the
// processor time and memory it used, with the ones pointed out whose memory keeps growing.

import { h, s, fill } from '../core/dom.js';
import { get } from '../core/api.js';
import { href, live } from '../core/router.js';
import { ago, bytes, count, dayTime, duration, plural, span } from '../core/format.js';
import { byteTicks, byteUnit, linear } from '../core/scale.js';
import { rangeWords, serviceName } from '../core/state.js';
import { timeLines } from '../charts/time.js';
import { badge, chartPanel, dataTable, failureCell, notice, panel, stat } from '../ui/parts.js';
import { kqlTest } from '../ui/search.js';

const ROLES = { server: 'Server', worker: 'Queue worker', daemon: 'Running command', command: 'Command' };

/** The eight series colours, in their order. A ninth process is not given a colour of its own. */
const SERIES = [1, 2, 3, 4, 5, 6, 7, 8].map((index) => `var(--series-${index})`);

/** What a process is called: its pod when it runs in one, else the name it records under. */
function nameOf(row) {
  return row.pod || row.instance;
}

/** The share of a limit that is used, as a thin bar that says when little is left. */
function meter(used, limit) {
  if (!limit || used === null || used === undefined) return null;
  const share = Math.min(1, used / limit);
  const state = share >= 0.9 ? 'critical' : share >= 0.75 ? 'warning' : null;
  return h('span.meter', { dataset: { state }, 'aria-hidden': 'true' }, h('span', { style: { width: `${Math.max(4, share * 100)}%` } }));
}

/**
 * Memory over the window as a small line. It is drawn from a little under its lowest
 * reading, not from nothing, so that a climb shows; what a process gains while it starts
 * is still nearly level.
 */
function trend(values, width = 72, height = 18) {
  const points = values.map((value, index) => [index, value]).filter(([, value]) => value !== null && value !== undefined);
  if (points.length < 3) return null;
  const low = Math.min(...points.map(([, value]) => value));
  const high = Math.max(...points.map(([, value]) => value));
  const x = linear(0, Math.max(1, values.length - 1), 1, width - 1);
  const y = linear(low * 0.8, Math.max(high * 1.05, 1), height - 1.5, 1.5);
  const d = points.map(([index, value], i) => `${i ? 'L' : 'M'}${x(index).toFixed(1)},${y(value).toFixed(1)}`).join('');
  return s('svg.spark', { width, height, viewBox: `0 0 ${width} ${height}`, 'aria-hidden': 'true' }, s('path', { d }));
}

/** "about 5 hours", "about 40 minutes", "about 3 days". */
function about(hours) {
  if (hours < 1) return `about ${Math.max(1, Math.round(hours * 60))} minutes`;
  if (hours < 48) return `about ${Math.round(hours)} hour${Math.round(hours) === 1 ? '' : 's'}`;
  return `about ${Math.round(hours / 24)} days`;
}

/** What is known about memory that keeps growing, in a sentence. */
function growthSentence(row) {
  const growth = row.growth;
  const gained = growth.to - growth.from;
  const grew = `${bytes(Math.round(gained))} in ${span(growth.over * 1000)}, ${bytes(Math.round(growth.per_hour))} an hour`;
  // A process that has stopped is still pointed out for the window that holds its climb:
  // one that was killed for running out of memory is the one being looked for. Its memory
  // grew, and reaches no limit any more.
  if (!row.up) return `${nameOf(row)} had gained ${grew}, and had not given any of it back when it was last heard from, ${ago(row.seen_at)}.`;
  let text = `${nameOf(row)} has gained ${grew}, and has not given any of it back.`;
  if (growth.hours_left !== null && growth.hours_left !== undefined && row.memory_limit) {
    text += ` At this rate it reaches its limit of ${bytes(row.memory_limit)} in ${about(growth.hours_left)}.`;
  }
  return text;
}

function processCell(row) {
  const where = [row.container, row.pod && row.pod !== row.instance ? row.instance : null, row.node ? `on ${row.node}` : null].filter(Boolean).join(', ');
  return [
    h('a', { href: href('/traces', { q: kqlTest('instance', row.instance) }), title: 'Search what this process ran' }, nameOf(row)),
    ' ',
    h('span.tag', ROLES[row.role] || row.role || 'Process'),
    where ? h('div.muted', where) : null,
  ];
}

/** How long ago a moment was, as a length of time: "a few seconds", "12 min", "3 h", "5 days". */
function since(ms, now = Date.now()) {
  const seconds = Math.max(0, (now - ms) / 1000);
  if (seconds < 60) return 'a few seconds';
  if (seconds < 3600) return `${Math.floor(seconds / 60)} min`;
  if (seconds < 86_400 * 2) return `${Math.floor(seconds / 3600)} h`;
  return `${Math.floor(seconds / 86_400)} days`;
}

function stateCell(row) {
  if (row.up) return [badge('good', 'Up'), h('div.muted', { title: `Started ${dayTime(row.started_at, true)}` }, `for ${since(row.started_at)}`)];
  return [h('span.tag', 'Silent'), h('div.muted', { title: dayTime(row.seen_at, true) }, `last heard ${ago(row.seen_at)}`)];
}

function cpuCell(row) {
  if (row.cpu === null || row.cpu === undefined) return h('span.muted', '–');
  const limit = row.cpu_limit || row.cpus;
  return h('span', { title: limit ? `${row.cpu} of ${limit} ${row.cpu_limit ? 'allowed' : 'there are'}` : null }, meter(row.cpu, limit), ' ', h('span.num', row.cpu < 0.995 ? `${Math.round(row.cpu * 100)}%` : `${row.cpu.toFixed(1)}×`));
}

/** What the figure of a process's memory stands for, and what it leaves out, in words. */
function memoryWords(row) {
  const parts = [`${bytes(row.memory)} of its own now${row.memory_limit ? `, of ${bytes(row.memory_limit)} allowed` : ''}`, `${bytes(row.memory_max || row.memory)} at most in this window`];
  // What ps and top show is larger: it counts the files a process has mapped, its own program among them.
  if (row.resident_max && row.resident_max > (row.memory_max || row.memory)) parts.push(`${bytes(row.resident_max)} with the files it has mapped`);
  return parts.join('; ');
}

function memoryCell(row) {
  if (row.memory === null || row.memory === undefined) return h('span.muted', '–');
  return h(
    'span',
    { title: memoryWords(row) },
    meter(row.memory, row.memory_limit),
    row.memory_limit ? ' ' : null,
    h('span.num', bytes(row.memory)),
    ' ',
    trend(row.memory_series || []),
  );
}

function growthCell(row) {
  if (!row.growth) return h('span.muted', '–');
  return h('span', { title: growthSentence(row) }, badge('warning', `${bytes(Math.round(row.growth.per_hour))} an hour`));
}

/** The processes under headings that say where they run, when any of them says so. */
function grouped(rows) {
  const place = (row) => [row.cluster, row.namespace].filter(Boolean).join(' / ');
  const groups = new Map();
  for (const row of rows) {
    const key = place(row);
    if (!groups.has(key)) groups.set(key, []);
    groups.get(key).push(row);
  }
  const columns = [
    { key: 'name', label: 'Process', grow: true, cell: processCell },
    { key: 'state', label: 'State', cell: stateCell },
    { key: 'release', label: 'Release', cell: (row) => row.release || h('span.muted', '–') },
    { key: 'requests', label: 'Requests', num: true, cell: (row) => count(row.requests.count) },
    { key: 'failed', label: 'Server errors', cell: (row) => (row.requests.count ? failureCell(row.requests.failed, row.requests.count) : h('span.muted', '–')) },
    { key: 'avg', label: 'Average', num: true, cell: (row) => duration(row.requests.avg) },
    { key: 'jobs', label: 'Job runs', num: true, cell: (row) => [count(row.jobs.count), row.jobs.failed ? [' ', badge('critical', `${count(row.jobs.failed)} failed`)] : null] },
    { key: 'cpu', label: 'Processor', cell: cpuCell },
    { key: 'memory', label: 'Memory', cell: memoryCell },
    { key: 'growth', label: 'Memory growth', cell: growthCell },
  ];
  // One table when nothing says where: headings would only say "elsewhere".
  if (groups.size === 1 && groups.has('')) return dataTable({ rows, columns });
  return [...groups.entries()]
    .sort(([a], [b]) => a.localeCompare(b))
    .map(([key, members]) => h('div.place', h('h3.place-name', key || 'Elsewhere', h('span.muted', ` ${plural(members.length, 'process', 'processes')}`)), dataTable({ rows: members, columns })));
}

function lead(data) {
  const { summary } = data;
  const words = rangeWords(dayTime);
  if (!summary.instances) {
    return [
      h('p.lead', `No server or queue worker of ${serviceName()} was heard from in ${words}.`),
      h('p.lead-note', 'A server or a queue worker says that it is alive every half minute while it runs, and is listed here from its first sign. Console commands are not: they run and end.'),
    ];
  }
  const { instances: ran, up } = summary;
  const ofService = `of ${serviceName()} that ran in ${words}`;
  let said;
  if (ran === 1) said = `The one process ${ofService} is ${up ? 'up' : 'silent'}.`;
  else if (up === ran) said = `All ${count(ran)} processes ${ofService} are up.`;
  else if (!up) said = `None of the ${count(ran)} processes ${ofService} is up.`;
  else said = `${count(up)} of the ${count(ran)} processes ${ofService} ${up === 1 ? 'is' : 'are'} up.`;
  const keeps = ran === 1 ? 'It keeps' : summary.growing === 1 ? 'One keeps' : `${count(summary.growing)} keep`;
  return [
    h('p.lead', said),
    summary.growing ? h('p.lead-note', `${keeps} taking more memory without giving it back.`) : null,
  ];
}

export function instances({ outlet, shell }) {
  shell.title([{ label: 'Instances' }]);

  const leadHost = h('div');
  const statsHost = h('div.stats');
  const growingHost = h('div');
  const tableHost = h('div');
  const memory = chartPanel({ title: 'Memory', make: (el) => timeLines(el, { format: bytes, ticks: byteTicks, unit: byteUnit }), format: bytes, mark: 'line' });
  // What the figure is, once and where it is first read.
  const OWN = 'Its heap and its stacks: what a process asked for and has not given back. The files it has mapped are left out.';

  fill(outlet, leadHost, statsHost, growingHost, memory.node, panel({ title: 'Processes', note: 'The servers and queue workers that were alive in this window, with what each ran and used. A console command runs and ends: it is on the Traces page, with where it ran.', body: tableHost, flush: true }));

  const stop = live(
    outlet,
    (signal) => get('/instances', {}, signal),
    (data) => {
      const { rows, summary } = data;
      fill(leadHost, lead(data));

      const up = rows.filter((row) => row.up);
      const cores = up.reduce((sum, row) => sum + (row.cpu || 0), 0);
      const held = up.reduce((sum, row) => sum + (row.memory || 0), 0);
      fill(
        statsHost,
        stat({ label: 'Processes up', value: `${summary.up} of ${summary.instances}`, note: summary.up === summary.instances ? 'none silent' : `${summary.instances - summary.up} silent or stopped` }),
        stat({ label: 'Processor', value: up.some((row) => row.cpu !== null && row.cpu !== undefined) ? cores.toFixed(2) : '–', note: 'cores kept busy on average, by the processes that are up' }),
        stat({ label: 'Memory', value: up.some((row) => row.memory) ? bytes(held) : '–', note: 'of their own, held now by the processes that are up' }),
        stat({ label: 'Memory that keeps growing', value: count(summary.growing), note: summary.growing ? 'see below' : 'no process stands out' }),
      );

      const growing = rows.filter((row) => row.growth);
      fill(
        growingHost,
        growing.length
          ? panel({
              title: 'Memory that keeps growing',
              note: 'A process that takes more and more and gives nothing back runs out in the end.',
              body: [
                growing.map((row) => h('div.advice', h('div.advice-head', badge('warning', row.up ? 'Keeps growing' : 'Kept growing'), h('strong', nameOf(row))), h('p', growthSentence(row)))),
                h(
                  'p.muted',
                  { style: { 'margin-top': '0.75rem' } },
                  'Memory that only grows is usually a cache or a map with no limit, a list that is added to and never cleared, or tasks that are started and never end. Memory that climbs and comes back down is not pointed out.',
                ),
              ],
            })
          : null,
      );

      // The eight that hold the most: a ninth line would need a colour that stands for nothing.
      const charted = rows
        .filter((row) => (row.memory_series || []).some((value) => value !== null && value !== undefined))
        .sort((a, b) => (b.memory_max || 0) - (a.memory_max || 0))
        .slice(0, SERIES.length);
      memory.node.hidden = !charted.length;
      if (charted.length) {
        memory.update(
          { from: data.from, to: data.to, slot: data.slot, t: data.t, series: charted.map((row, index) => ({ label: nameOf(row), color: SERIES[index], values: row.memory_series })) },
          {
            legendValues: charted.map((row) => bytes(row.memory)),
            noteText: rows.length > charted.length ? `The memory of its own that each process held, for the ${charted.length} that held the most of ${rows.length}. ${OWN}` : `The memory of its own that each process held through the window. ${OWN}`,
          },
        );
      }

      fill(
        tableHost,
        rows.length
          ? grouped(rows)
          : h('div.panel-body', notice('No processes in this window', h('p', 'Choose a longer window, or start the application: a process is listed from the first time it says that it is alive.'))),
      );
    },
  );

  return {
    destroy() {
      stop();
      memory.destroy();
    },
  };
}
