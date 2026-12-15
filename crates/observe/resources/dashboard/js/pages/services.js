// The services a dashboard shows: how each is doing, how many of its processes are up,
// and which service hands work to which.

import { h, fill } from '../core/dom.js';
import { get } from '../core/api.js';
import { href, live } from '../core/router.js';
import { ago, count, dayTime, duration, plural } from '../core/format.js';
import { config, rangeWords } from '../core/state.js';
import { serviceMap } from '../charts/map.js';
import { badge, dataTable, failureCell, notice, panel } from '../ui/parts.js';

/** How many of a service's processes are up, said with a state: all, some or none. */
function upCell(row) {
  if (!row.instances) return h('span.muted', 'None seen');
  const words = `${row.up} of ${row.instances} up`;
  if (row.up === row.instances) return badge('good', words);
  return badge(row.up ? 'warning' : 'critical', words);
}

function lead(data) {
  const { rows } = data;
  const words = rangeWords(dayTime);
  if (!rows.length) {
    return [
      h('p.lead', 'No service has recorded anything yet.'),
      h('p.lead-note', 'A service appears here a few seconds after its first request, once it records into the database this dashboard reads.'),
    ];
  }
  const processes = rows.reduce((sum, row) => sum + row.instances, 0);
  const up = rows.reduce((sum, row) => sum + row.up, 0);
  const silent = rows.filter((row) => row.instances && !row.up);
  let sentence = `${plural(rows.length, 'service')}, and ${up === processes ? `all ${plural(processes, 'process', 'processes')} that ran in ${words} are up` : `${up} of the ${plural(processes, 'process', 'processes')} that ran in ${words} are up`}.`;
  if (!processes) sentence = `${plural(rows.length, 'service')}, and none of them had a process running in ${words}.`;
  return [
    h('p.lead', sentence),
    silent.length ? h('p.lead-note', `Nothing has been heard from ${silent.map((row) => row.name).join(', ')} for more than a minute and a half.`) : null,
  ];
}

export function services({ outlet, shell }) {
  shell.title([{ label: 'Services' }]);

  const leadHost = h('div');
  const listHost = h('div');
  const mapHost = h('div');
  const callsHost = h('div');

  fill(
    outlet,
    leadHost,
    panel({ title: 'Services', note: 'Every service this dashboard shows. Open one to see its pages.', body: listHost, flush: true }),
    panel({ title: 'Who calls whom', note: 'Requests one service makes to another, and jobs one dispatches for another to run.', body: [mapHost, callsHost], flush: true }),
  );

  const stop = live(
    outlet,
    (signal) => get('/services', {}, signal),
    (data) => {
      fill(leadHost, lead(data));
      fill(
        listHost,
        dataTable({
          rows: data.rows,
          empty: h('div.panel-body', notice('No service yet', h('p', 'Start a service with ', h('code', 'OBSERVE_MODE=record'), ' and the same database as this dashboard.'))),
          columns: [
            {
              key: 'name',
              label: 'Service',
              grow: true,
              cell: (row) => [h('a.service-name', { href: href('/', { service: row.name }) }, row.name), row.own && config.mode !== 'dashboard' ? [' ', h('span.tag', 'This application')] : null],
            },
            { key: 'up', label: 'Processes', cell: upCell },
            { key: 'requests', label: 'Requests', num: true, cell: (row) => count(row.requests.count) },
            { key: 'failed', label: 'Server errors', cell: (row) => (row.requests.count ? failureCell(row.requests.failed, row.requests.count) : h('span.muted', '–')) },
            { key: 'avg', label: 'Average', num: true, cell: (row) => duration(row.requests.avg) },
            { key: 'p95', label: '95% within', num: true, cell: (row) => duration(row.requests.p95) },
            { key: 'jobs', label: 'Job runs', num: true, cell: (row) => [count(row.jobs.count), row.jobs.failed ? [' ', badge('critical', `${count(row.jobs.failed)} failed`)] : null] },
            { key: 'errors', label: 'Open errors', num: true, cell: (row) => (row.errors ? h('a', { href: href('/errors', { service: row.name }) }, count(row.errors)) : h('span.muted', '0')) },
            { key: 'seen', label: 'Last heard', cell: (row) => (row.seen_at ? h('span', { title: dayTime(row.seen_at, true) }, ago(row.seen_at)) : h('span.muted', '–')) },
          ],
        }),
      );

      const calls = data.calls || [];
      fill(mapHost, data.rows.length > 1 && calls.length ? serviceMap(data.rows, calls) : null);
      fill(
        callsHost,
        calls.length
          ? [
              dataTable({
                rows: calls,
                columns: [
                  { key: 'from', label: 'From', cell: (row) => h('a', { href: href('/', { service: row.from }) }, row.from) },
                  { key: 'to', label: 'To', cell: (row) => h('a', { href: href('/', { service: row.to }) }, row.to) },
                  { key: 'kind', label: 'What', cell: (row) => (row.kind === 'job' ? 'Dispatches jobs' : 'Makes requests') },
                  { key: 'count', label: 'Seen', num: true, cell: (row) => count(row.count) },
                  { key: 'failed', label: 'Failed', cell: (row) => failureCell(row.failed, row.count) },
                  { key: 'avg', label: 'Average', num: true, cell: (row) => duration(row.avg) },
                ],
              }),
              h(
                'p.table-foot',
                data.calls_sampled
                  ? 'Counted among the newest 5,000 calls whose two ends were both kept one by one. With a sample rate below 1, more calls were made than are counted here.'
                  : 'Counted among the calls whose two ends were both kept one by one. With a sample rate below 1, more calls were made than are counted here.',
              ),
            ]
          : h(
              'div.panel-body',
              notice(
                'No calls between these services were seen',
                h('p', 'A request one service makes to another with Laravel\'s HTTP client carries its trace along, and shows here once both services record. A service with ', h('code', 'OBSERVE_PROPAGATE=false'), ' sends and takes no trace.'),
              ),
            ),
      );
    },
  );

  return { destroy: stop };
}
