// Calls to the dashboard's JSON API.

import { config, rangeParams } from './state.js';

export class ApiError extends Error {
  constructor(status, message) {
    super(message);
    this.name = 'ApiError';
    this.status = status;
  }
}

// No filter is longer than this. A longer one says nothing more, and an address that grows
// without end stops fitting where addresses are kept.
const PARAM_LIMIT = 200;

// Tells Laravel that a script is asking, not someone following a link: it answers problems
// in JSON, and it doesn't keep the address as the page to go back to.
const SCRIPTED = { Accept: 'application/json', 'X-Requested-With': 'XMLHttpRequest' };

function url(path, params) {
  const target = new URL(`${config.base}/api${path}`, location.origin);
  for (const [key, value] of Object.entries(params)) {
    if (value !== null && value !== undefined && value !== '') {
      target.searchParams.set(key, String(value).slice(0, PARAM_LIMIT));
    }
  }
  return target;
}

async function read(response) {
  if (response.ok) return response.json();
  let message = '';
  try {
    const body = await response.json();
    message = body.message || '';
  } catch {
    // Not JSON: keep the status alone.
  }
  throw new ApiError(response.status, message || `The server answered ${response.status}.`);
}

/** GET a resource for the current time window. */
export async function get(path, params = {}, signal) {
  const response = await fetch(url(path, { ...rangeParams(), ...params }), {
    headers: SCRIPTED,
    credentials: 'same-origin',
    signal,
  });
  return read(response);
}

/** POST a change. */
export async function post(path, body = {}) {
  const response = await fetch(url(path, {}), {
    method: 'POST',
    headers: { ...SCRIPTED, 'Content-Type': 'application/json', 'X-CSRF-TOKEN': config.csrf || '' },
    credentials: 'same-origin',
    body: JSON.stringify(body),
  });
  return read(response);
}
