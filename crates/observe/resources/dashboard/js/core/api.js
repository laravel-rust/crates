// Calls to the dashboard's JSON API.

import { config, rangeParams, serviceParams } from './state.js';

export class ApiError extends Error {
  constructor(status, message, body = null) {
    super(message);
    this.name = 'ApiError';
    this.status = status;
    /** What the server said besides the message: for a search it can't read, where the trouble is. */
    this.body = body;
    /** Whether a change was refused because the page's token no longer goes with the session. */
    this.expired = false;
  }
}

// No filter is longer than this. A longer one says nothing more, and an address that grows
// without end stops fitting where addresses are kept.
const PARAM_LIMIT = 200;

/**
 * The longest search the server reads, in characters. A longer one is not cut to fit, which
 * would make another search of it: one character more than the limit is sent, and the
 * server refuses it. The search bar says so itself before it comes to that.
 */
export const QUERY_LIMIT = 2000;

// Tells Laravel that a script is asking, not someone following a link: it answers problems
// in JSON, and it doesn't keep the address as the page to go back to.
const SCRIPTED = { Accept: 'application/json', 'X-Requested-With': 'XMLHttpRequest' };

function url(path, params) {
  const target = new URL(`${config.base}/api${path}`, location.origin);
  for (const [key, value] of Object.entries(params)) {
    if (value !== null && value !== undefined && value !== '') {
      target.searchParams.set(key, key === 'q' ? [...String(value)].slice(0, QUERY_LIMIT + 1).join('') : String(value).slice(0, PARAM_LIMIT));
    }
  }
  return target;
}

async function read(response) {
  if (response.ok) return response.json();
  let message = '';
  let body = null;
  try {
    body = await response.json();
    message = body.message || '';
  } catch {
    // Not JSON: keep the status alone.
  }
  const error = new ApiError(response.status, message || `The server answered ${response.status}.`, body);
  // Laravel refuses a change whose token doesn't match the session with 403, as it refuses
  // one that isn't allowed, and says which of the two it is in a header.
  error.expired = response.headers.get('X-CSRF-Error') === 'token-mismatch';
  throw error;
}

/** The reader's time zone in minutes east of UTC, for the dates a search writes without one. */
function zone() {
  return -new Date().getTimezoneOffset();
}

/** GET a resource for the current time window. */
export async function get(path, params = {}, signal) {
  const response = await fetch(url(path, { ...rangeParams(), ...(params.q ? { tz: zone() } : {}), ...params }), {
    headers: SCRIPTED,
    credentials: 'same-origin',
    signal,
  });
  return read(response);
}

/** POST a change. */
export async function post(path, body = {}) {
  const response = await fetch(url(path, serviceParams()), {
    method: 'POST',
    headers: { ...SCRIPTED, 'Content-Type': 'application/json', 'X-CSRF-TOKEN': config.csrf || '' },
    credentials: 'same-origin',
    body: JSON.stringify(body),
  });
  return read(response);
}
