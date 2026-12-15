// laravel-observe dashboard: start the frame and register the pages.

import { h, fill } from './core/dom.js';
import { config, seen } from './core/state.js';
import { shell } from './ui/shell.js';
import { route, start } from './core/router.js';
import { KINDS } from './ui/parts.js';
import { overview } from './pages/overview.js';
import { operations } from './pages/operations.js';
import { operation } from './pages/operation.js';
import { entry } from './pages/entry.js';
import { errors } from './pages/errors.js';
import { error } from './pages/error.js';
import { traces } from './pages/traces.js';
import { logs } from './pages/logs.js';
import { slowQueries } from './pages/slow-queries.js';
import { functions } from './pages/functions.js';
import { services } from './pages/services.js';
import { instances } from './pages/instances.js';

const frame = shell(document.getElementById('app'));
const page = (view, extra = {}) => (args) => view({ ...args, ...extra, shell: frame });

route('/', page(overview));
route('/services', page(services));
route('/instances', page(instances));
for (const [kind, meta] of Object.entries(KINDS)) {
  route(meta.path, page(operations, { kind }));
  route(`${meta.path}/:id`, page(operation, { kind }));
}
route('/errors', page(errors));
route('/errors/:id', page(error));
route('/traces', page(traces));
route('/traces/:id', page(entry));
route('/logs', page(logs));
route('/slow-queries', page(slowQueries));
route('/functions', page(functions));

/**
 * A dashboard that only serves shows what other applications record. Until one has, there
 * is nothing to ask the server for: the page says so, and starts when the first appears.
 */
async function begin() {
  if (config.mode === 'dashboard') {
    await frame.ready;
    if (!seen.app) {
      frame.title([{ label: 'Waiting for a service' }]);
      fill(
        frame.outlet,
        h(
          'div.notice',
          { role: 'status' },
          h('h2', 'No service has recorded anything yet'),
          h('p', 'This dashboard shows what other applications record. Start one with ', h('code', 'OBSERVE_MODE=record'), ' and the same database as this dashboard, and it appears here a few seconds after its first request.'),
          h('p.muted', 'This page looks again every few seconds.'),
        ),
      );
      await frame.service;
    }
  }
  start(frame.outlet, frame.navigated);
}

begin();
