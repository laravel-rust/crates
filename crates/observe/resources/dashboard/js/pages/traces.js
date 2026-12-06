// Search single executions: requests, job runs, commands and scheduled runs.

import { h, fill, icon } from '../core/dom.js';
import { get } from '../core/api.js';
import { href, live, remember } from '../core/router.js';
import { dayTime, duration, methodAndName } from '../core/format.js';
import { KINDS, KIND_NOUNS, dataTable, notice, outcomeBadge, panel } from '../ui/parts.js';

const KIND_CHOICES = [['', 'Everything'], ...Object.keys(KIND_NOUNS).map((kind) => [kind, KINDS[kind].title])];

export function traces({ outlet, shell, query }) {
  shell.title([{ label: 'Traces' }]);

  const state = {
    kind: query.get('kind') || '',
    order: query.get('order') || 'latest',
    search: query.get('search') || '',
    min: query.get('min') || '',
    trace: query.get('trace') || '',
    user: query.get('user') || '',
  };
  const tableHost = h('div');
  let typing = null;
  const later = () => {
    clearTimeout(typing);
    typing = setTimeout(reload, 250);
  };

  const kind = h('select', { 'aria-label': 'Kind of work', onchange: (event) => ((state.kind = event.target.value), reload()) }, KIND_CHOICES.map(([value, label]) => h('option', { value, selected: state.kind === value }, label)));
  const order = h(
    'select',
    { 'aria-label': 'Which executions', onchange: (event) => ((state.order = event.target.value), reload()) },
    [['latest', 'Latest first'], ['slowest', 'Slowest first'], ['failed', 'Failed only']].map(([value, label]) => h('option', { value, selected: state.order === value }, label)),
  );
  const search = h('input', { type: 'search', placeholder: 'Name, path or error', value: state.search, 'aria-label': 'Filter by name, path or error', oninput: (event) => ((state.search = event.target.value.trim()), later()) });
  const minimum = h('input', { type: 'number', min: '0', step: '50', placeholder: '0', value: state.min, id: 'traces-min', style: { width: '5rem' }, oninput: (event) => ((state.min = event.target.value), later()) });
  const user = h('input', { type: 'search', placeholder: 'Anyone', value: state.user, id: 'traces-user', style: { width: '9rem' }, oninput: (event) => ((state.user = event.target.value.trim()), later()) });
  const trace = h('input', { type: 'search', placeholder: 'Any', value: state.trace, id: 'traces-trace', style: { width: '13rem' }, class: 'mono', oninput: (event) => ((state.trace = event.target.value.trim()), later()) });

  fill(
    outlet,
    h(
      'div.filters',
      h('div.field', kind),
      h('div.field', order),
      h('div.field', icon('search'), search),
      h('div.field', h('label', { for: 'traces-min' }, 'At least'), minimum, h('span.muted', 'ms')),
      h('div.field', h('label', { for: 'traces-user' }, 'User'), user),
      h('div.field', h('label', { for: 'traces-trace' }, 'Trace'), trace),
    ),
    panel({ body: tableHost, flush: true }),
  );

  let stop = () => {};
  function reload() {
    remember({ ...state, order: state.order === 'latest' ? null : state.order });
    stop();
    stop = live(
      outlet,
      (signal) => get('/entries', { kind: state.kind, order: state.order, search: state.search, min: state.min ? Math.round(Number(state.min) * 1000) : '', trace: state.trace, user: state.user }, signal),
      (data) =>
        fill(
          tableHost,
          dataTable({
            rows: data.rows,
            empty: notice('No executions match', h('p', 'Widen the window or loosen the filters. Single executions are kept for a limited time; the figures on the other pages cover everything.')),
            columns: [
              { key: 'started', label: 'Started', cell: (row) => h('a', { href: href(`/traces/${row.id}`), style: { 'text-decoration': 'none', 'font-weight': '500' } }, dayTime(row.started_at, true)) },
              { key: 'kind', label: 'Kind', cell: (row) => h('span.muted', KIND_NOUNS[row.kind] || row.kind) },
              { key: 'name', label: 'What', grow: true, cell: (row) => { const [method, name] = methodAndName(row.method, row.name); return [method ? [h('span.method', method), name] : name, row.error ? h('div.muted', row.error) : null]; } },
              { key: 'outcome', label: 'Outcome', cell: (row) => outcomeBadge(row) },
              { key: 'duration', label: 'Took', num: true, cell: (row) => duration(row.duration) },
              { key: 'spans', label: 'Spans', num: true, cell: (row) => row.spans },
              { key: 'user', label: 'User', cell: (row) => row.user || h('span.muted', '–') },
            ],
          }),
        ),
    );
  }
  reload();

  return {
    destroy() {
      stop();
      clearTimeout(typing);
    },
  };
}
