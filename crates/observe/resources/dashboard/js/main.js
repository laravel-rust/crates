// laravel-observe dashboard: start the frame and register the pages.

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

const frame = shell(document.getElementById('app'));
const page = (view, extra = {}) => (args) => view({ ...args, ...extra, shell: frame });

route('/', page(overview));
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

start(frame.outlet, frame.navigated);
