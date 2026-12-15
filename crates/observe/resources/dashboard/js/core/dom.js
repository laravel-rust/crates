// Small DOM helpers. Text always goes in as text nodes, never as markup, so
// names that come from the application (routes, job names, SQL) cannot inject HTML.

const SVG_NS = 'http://www.w3.org/2000/svg';

function append(parent, child) {
  if (child === null || child === undefined || child === false || child === true) return;
  if (Array.isArray(child)) {
    for (const item of child) append(parent, item);
  } else if (child instanceof Node) {
    parent.appendChild(child);
  } else {
    parent.appendChild(document.createTextNode(String(child)));
  }
}

function setAttrs(el, attrs) {
  for (const [key, value] of Object.entries(attrs)) {
    if (value === null || value === undefined || value === false) continue;
    if (key === 'class') {
      const current = el.getAttribute('class');
      el.setAttribute('class', current ? `${current} ${value}` : value);
    } else if (key === 'style') {
      for (const [prop, v] of Object.entries(value)) el.style.setProperty(prop, v);
    } else if (key === 'dataset') {
      for (const [name, v] of Object.entries(value)) if (v !== null && v !== undefined) el.dataset[name] = v;
    } else if (key.startsWith('on') && typeof value === 'function') {
      el.addEventListener(key.slice(2), value);
    } else if (value === true) {
      el.setAttribute(key, '');
    } else {
      el.setAttribute(key, String(value));
    }
  }
}

function build(ns, spec, args) {
  const [tagAndId, ...classes] = spec.split('.');
  const [tag, id] = tagAndId.split('#');
  const el = ns ? document.createElementNS(ns, tag) : document.createElement(tag || 'div');
  if (id) el.id = id;
  if (classes.length) el.setAttribute('class', classes.join(' '));
  let start = 0;
  const first = args[0];
  if (first && typeof first === 'object' && !(first instanceof Node) && !Array.isArray(first)) {
    setAttrs(el, first);
    start = 1;
  }
  for (let i = start; i < args.length; i += 1) append(el, args[i]);
  return el;
}

/** Create an HTML element: `h('a.nav-link', { href }, 'Requests')`. */
export function h(spec, ...args) {
  return build(null, spec, args);
}

/** Create an SVG element: `s('rect', { x, y, width, height })`. */
export function s(spec, ...args) {
  return build(SVG_NS, spec, args);
}

/** Replace everything inside `el` with the given children. */
export function fill(el, ...children) {
  el.replaceChildren();
  for (const child of children) append(el, child);
  return el;
}

/** Listen, and get back a function that stops listening. */
export function on(target, type, handler, options) {
  target.addEventListener(type, handler, options);
  return () => target.removeEventListener(type, handler, options);
}

/** Call `fn(width)` now and whenever the element's width changes. Returns a stop function. */
export function onWidth(el, fn) {
  let last = -1;
  const observer = new ResizeObserver((entries) => {
    const width = Math.floor(entries[0].contentRect.width);
    if (width !== last && width > 0) {
      last = width;
      fn(width);
    }
  });
  observer.observe(el);
  return () => observer.disconnect();
}

const ICONS = {
  good: 'M3 8.5l3.2 3L13 4.5',
  warning: 'M8 2.2l6.3 11.3H1.7zM8 6.5v3.4M8 11.6v.1',
  serious: 'M8 1.8l6.2 6.2L8 14.2 1.8 8zM8 5.2v3.6M8 10.6v.1',
  critical: 'M8 1.5a6.5 6.5 0 110 13 6.5 6.5 0 010-13zM5.6 5.6l4.8 4.8M10.4 5.6l-4.8 4.8',
  neutral: 'M8 4.5a3.5 3.5 0 110 7 3.5 3.5 0 010-7z',
  up: 'M8 13V3.5M4 7.2l4-4 4 4',
  down: 'M8 3v9.5M4 8.8l4 4 4-4',
  asc: 'M3 10.5L8 5l5 5.5',
  desc: 'M3 5.5L8 11l5-5.5',
  close: 'M3.5 3.5l9 9M12.5 3.5l-9 9',
  search: 'M7 2.5a4.5 4.5 0 110 9 4.5 4.5 0 010-9zM10.4 10.4l3.6 3.6',
  table: 'M2 3.5h12v9H2zM2 6.5h12M2 9.5h12M6 3.5v9',
  chart: 'M2.5 13.5v-4M6.2 13.5v-8M9.8 13.5v-6M13.5 13.5v-11',
  copy: 'M5.5 5.5h8v8h-8zM2.5 10.5v-8h8',
  sun: 'M8 5a3 3 0 110 6 3 3 0 010-6zM8 1v1.6M8 13.4V15M1 8h1.6M13.4 8H15M3 3l1.2 1.2M11.8 11.8L13 13M13 3l-1.2 1.2M4.2 11.8L3 13',
  moon: 'M13.2 9.6A5.6 5.6 0 016.4 2.8a5.6 5.6 0 106.8 6.8z',
  refresh: 'M13 8a5 5 0 11-1.6-3.7M13 2.5v2.4h-2.4',
  plus: 'M8 3.5v9M3.5 8h9',
  minus: 'M3.5 8h9',
  help: 'M8 1.5a6.5 6.5 0 110 13 6.5 6.5 0 010-13zM6.2 6.3a1.9 1.9 0 113 1.5c-.7.5-1.2.9-1.2 1.8M8 11.6v.1',
  download: 'M8 2.5v8M4.8 7.6L8 10.8l3.2-3.2M2.8 13.5h10.4',
  clock: 'M8 1.5a6.5 6.5 0 110 13 6.5 6.5 0 010-13zM8 4.5V8l2.4 1.6',
  graph: 'M2 3h4v3H2zM10 2h4v3h-4zM10 11h4v3h-4zM6 4.5h1.8a1 1 0 011 1v6a1 1 0 001 1H10M8.8 3.6H10',
  sequence: 'M3.5 2v12M12.5 2v12M3.5 5h8M10 3.6L11.6 5 10 6.4M12.5 10h-8M6 8.6L4.4 10 6 11.4',
  waterfall: 'M2 3.5h6M5 6.8h6M8 10.1h4M10 13.4h4',
};

/** A 16-unit line icon by name. Decorative unless given a label. */
export function icon(name, label) {
  const attrs = { viewBox: '0 0 16 16', fill: 'none', stroke: 'currentColor', 'stroke-width': '1.5', 'stroke-linecap': 'round', 'stroke-linejoin': 'round' };
  if (label) {
    attrs.role = 'img';
    attrs['aria-label'] = label;
  } else {
    attrs['aria-hidden'] = 'true';
  }
  return s('svg', attrs, s('path', { d: ICONS[name] || ICONS.neutral }));
}

/** Copy text and briefly confirm on the button that was pressed. */
export function copyButton(text, label = 'Copy') {
  const button = h('button.btn.btn-quiet', { type: 'button' }, icon('copy'), label);
  button.addEventListener('click', async () => {
    try {
      await navigator.clipboard.writeText(text);
      button.lastChild.textContent = 'Copied';
    } catch {
      button.lastChild.textContent = 'Copy failed';
    }
    setTimeout(() => {
      button.lastChild.textContent = label;
    }, 1600);
  });
  return button;
}

/** Hand the reader a file made here, in the page: a list as CSV. */
export function download(name, type, text) {
  const link = h('a', { href: URL.createObjectURL(new Blob([text], { type })), download: name });
  document.body.appendChild(link);
  link.click();
  link.remove();
  setTimeout(() => URL.revokeObjectURL(link.href), 1000);
}
