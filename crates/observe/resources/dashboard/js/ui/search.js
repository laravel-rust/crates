// The search bar: one query, in Kibana Query Language, for one list.
//
// The server reads the query; this only helps to write it: it suggests fields
// and values, remembers what was searched for, and shows where a query went
// wrong when the server says so.

import { h, fill, icon, download } from '../core/dom.js';
import { get, QUERY_LIMIT } from '../core/api.js';

/** The fields of every list, asked for once. */
let lists = null;

function fieldsOf(list) {
  if (!lists) {
    lists = get('/fields').then(
      (body) => body.lists || {},
      () => {
        // Asked again the next time a bar wants them.
        lists = null;
        return {};
      },
    );
  }
  return lists.then((all) => all[list] || { fields: [], examples: [], dynamic: null, item: 'row' });
}

const KEYWORDS = new Set(['and', 'or', 'not']);

/**
 * A value as a query takes it: as it is when it can be, in quotes when it holds
 * a space or a character the query language reads as its own.
 */
export function kqlValue(value) {
  const text = String(value);
  // A star is left to the quotes too: outside them it would stand for any characters.
  const plain = /^[^\s"\\()<>*]+$/.test(text) && !KEYWORDS.has(text.toLowerCase());
  return plain ? text : `"${text.replace(/\\/g, '\\\\').replace(/"/g, '\\"')}"`;
}

/** One test of a field, as a query writes it. */
export function kqlTest(field, value, negate = false) {
  return `${negate ? 'not ' : ''}${field}: ${kqlValue(value)}`;
}

/** A query with one more test: both must hold. */
export function kqlAnd(query, test) {
  const text = query.trim();
  if (!text) return test;
  // An `or` at the top would take the new test for one of its sides only.
  return `${/\sor\s/i.test(text) ? `(${text})` : text} and ${test}`;
}

const RECENT_KEPT = 8;

/**
 * The longest search a page keeps in its own address, measured as an address writes it.
 * An application that keeps its sessions in a cookie puts the address of the page its
 * reader is on into that cookie, and a browser drops a cookie over 4 KB, session and all.
 * A longer search runs like any other; a reload or a link won't bring it back, and the bar
 * says so.
 */
const ADDRESS_LIMIT = 700;

function recentOf(list) {
  try {
    const kept = JSON.parse(localStorage.getItem(`observe-search-${list}`) || '[]');
    return Array.isArray(kept) ? kept.filter((item) => typeof item === 'string').slice(0, RECENT_KEPT) : [];
  } catch {
    return [];
  }
}

function remember(list, query) {
  if (!query) return;
  try {
    const kept = [query, ...recentOf(list).filter((item) => item !== query)].slice(0, RECENT_KEPT);
    localStorage.setItem(`observe-search-${list}`, JSON.stringify(kept));
  } catch {
    // Storage can be unavailable; then nothing is remembered.
  }
}

/** The stretch of the query the caret is in: what would be replaced by a suggestion. */
function wordAt(text, caret) {
  let start = caret;
  while (start > 0 && !/[\s(]/.test(text[start - 1])) start -= 1;
  return { start, word: text.slice(start, caret) };
}

/** What can come at the caret: a field, a value of a field, or a word that joins two tests. */
function suggestionsFor(schema, text, caret) {
  const { start, word } = wordAt(text, caret);
  const before = text.slice(0, start).trimEnd();
  const lower = word.toLowerCase();
  const fieldNamed = (name) => schema.fields.find((field) => field.name === name.toLowerCase() || (field.aliases || []).includes(name.toLowerCase()));
  const valuesOf = (field, typed, replaceFrom) =>
    (field.values || [])
      .filter((value) => value.toLowerCase().startsWith(typed.toLowerCase()) && value.toLowerCase() !== typed.toLowerCase())
      .map((value) => ({ kind: 'value', label: value, note: field.name, insert: `${value} `, from: replaceFrom }));

  // `field:partial`, with the caret in the value.
  const colon = word.indexOf(':');
  if (colon > 0) {
    const field = fieldNamed(word.slice(0, colon));
    return field ? valuesOf(field, word.slice(colon + 1), start + colon + 1) : [];
  }

  // `field: partial` or `field >= partial`: the value after a space.
  const operator = /([A-Za-z_@][\w.@*]*)\s*(:|<=|>=|<|>)$/.exec(before);
  if (operator) {
    const field = fieldNamed(operator[1]);
    return field ? valuesOf(field, word, start) : [];
  }

  // After a whole test, what joins it to the next one.
  const open = before === '' || /(^|[\s(])(and|or|not)$/i.test(before) || before.endsWith('(');
  if (!open) {
    return ['and', 'or', 'and not']
      .filter((joint) => lower && joint.startsWith(lower) && joint !== lower)
      .map((joint) => ({ kind: 'joint', label: joint, note: '', insert: `${joint} `, from: start }));
  }

  // The start of a test: a field.
  const fields = schema.fields
    .filter((field) => !lower || field.name.startsWith(lower) || (field.aliases || []).some((alias) => alias.startsWith(lower)))
    .map((field) => ({ kind: 'field', label: field.name, type: field.type, note: field.about, insert: `${field.name}: `, from: start }));
  if (schema.dynamic && (!lower || schema.dynamic.prefix.startsWith(lower))) {
    fields.push({ kind: 'field', label: `${schema.dynamic.prefix}…`, type: 'any', note: schema.dynamic.about, insert: schema.dynamic.prefix, from: start });
  }
  return fields;
}

const TYPE_WORDS = {
  text: 'text',
  keyword: 'keyword',
  number: 'number',
  status: 'status',
  duration: 'duration',
  date: 'time',
  boolean: 'true or false',
  level: 'level',
  any: 'any',
};

/** A value that reads naturally for a field, for the examples in the help. */
const SAMPLES = {
  name: '/checkout/*',
  path: '/checkout/*',
  url: 'https://api.example.com/*',
  target: 'app::*',
  module: 'app::*',
  type: '*Error',
  function: 'render_*',
  location: 'src/handlers.rs*',
  table: 'order*',
  user: '*@example.com',
  trace: '4515b5d3*',
  error: '"timed out"',
  message: '"timed out"',
  statement: '"order by"',
  detail: '"order by"',
  fields: '"order=349"',
};

/**
 * How a search is written, with examples made of the list's own fields, so that every one
 * of them can be tried as it is.
 */
function rulesFor(schema) {
  const first = (test) => schema.fields.find(test);
  const valued = first((field) => (field.values || []).length > 1);
  const compared = first((field) => ['status', 'number', 'level'].includes(field.type));
  const keyword = first((field) => field.type === 'keyword' && !(field.values || []).length);
  const text = first((field) => field.type === 'text');
  const lasting = first((field) => field.type === 'duration');
  const dated = first((field) => field.type === 'date');
  const comparison = compared ? `${compared.name} ${compared.type === 'level' ? '>= warn' : compared.type === 'status' ? '>= 500' : '> 10'}` : null;
  const one = valued ? `${valued.name}: ${valued.values[0]}` : null;
  const rules = [];

  if (one) rules.push([one, 'A field, a colon and a value. Case does not matter.']);
  if (comparison) rules.push([comparison, 'Numbers, durations and times compare with <, <=, > and >=.']);
  if (one && comparison) rules.push([`${one} and not ${comparison}`, 'and, or and not join tests. and comes before or; parentheses group.']);
  if (valued) rules.push([`${valued.name}: (${valued.values[0]} or ${valued.values[1]})`, 'Several values for one field go in parentheses.']);
  if (keyword) rules.push([`${keyword.name}: ${SAMPLES[keyword.name] || 'abc*'}`, 'A star stands for any characters. A keyword matches as a whole, so add stars to match a part of it.']);
  if (text) rules.push([`${text.name}: ${SAMPLES[text.name] || '"two words"'}`, 'Text matches when it holds every word, in any order. Quotes hold a phrase together, and keep ( ) and * as they are.']);
  if (text || keyword) rules.push([`${(text || keyword).name}: *`, 'A star alone finds every row that has the field. With not, the rows that lack it.']);
  if (lasting) rules.push([`${lasting.name} > 1.5s`, 'Durations take us, ms, s, m and h. A number alone is milliseconds.']);
  if (dated) rules.push([`${dated.name} > now-15m`, 'Times are a date, a date and a time, a time today, or a distance from now.']);
  rules.push(['checkout timeout', 'Words without a field are looked for in the fields that hold names and messages. Every word must be found.']);
  return rules;
}

let nextId = 0;

/**
 * Build a search bar for `list`, starting from `value`. `onSearch(query)` runs when the
 * reader asks for a search: with the Search button, with Enter, or by picking a recent one.
 * `tools` go at the end of the row. `rows` returns what an export holds: `{ name, columns, rows }`.
 */
export function searchBar({ list, value = '', placeholder, onSearch, tools = null, rows = null }) {
  nextId += 1;
  const id = `kql-${nextId}`;
  let schema = { fields: [], examples: [], dynamic: null, item: 'row' };
  let options = [];
  let active = -1;
  // What the reader last asked for, the last search the server could read (which is what
  // the page shows), and the search it could not read, until another is asked for.
  let searched = value;
  let accepted = '';
  let refused = null;

  const input = h('input.kql-input', {
    type: 'text',
    value,
    placeholder: placeholder || 'Search',
    role: 'combobox',
    'aria-label': placeholder || 'Search',
    'aria-autocomplete': 'list',
    'aria-expanded': 'false',
    'aria-controls': `${id}-list`,
    'aria-describedby': `${id}-error`,
    autocomplete: 'off',
    autocapitalize: 'off',
    autocorrect: 'off',
    spellcheck: 'false',
    enterkeyhint: 'search',
  });
  const clear = h('button.kql-clear', { type: 'button', 'aria-label': 'Clear the search', hidden: !value }, icon('close'));
  // Out of the Tab order: a browser makes a list that scrolls a stop of its own, and Tab
  // from the input would go to it just as it closes, and so nowhere.
  const listbox = h('ul.kql-list', { id: `${id}-list`, role: 'listbox', 'aria-label': 'Suggestions', tabindex: '-1', hidden: true });
  // The input keeps the focus: a press anywhere in the suggestions must not take it away.
  listbox.addEventListener('mousedown', (event) => event.preventDefault());
  const problem = h('p.kql-error', { id: `${id}-error`, role: 'alert', hidden: true });
  const unkept = h('p.kql-note', { hidden: true }, 'This search is too long to keep in the address: a reload, or a link to this page, will not bring it back.');
  const help = h('div.kql-help', { id: `${id}-help`, hidden: true });
  const helpButton = h('button.btn.btn-quiet', { type: 'button', 'aria-expanded': 'false', 'aria-controls': `${id}-help` }, icon('help'), 'Syntax');
  const exportButton = rows
    ? h('button.btn.btn-quiet', { type: 'button', title: 'Download the rows on this page as CSV' }, icon('download'), 'Export')
    : null;

  const form = h(
    'form.kql',
    { role: 'search', novalidate: true },
    h('div.kql-row', h('div.kql-field', icon('search'), input, clear, listbox), h('button.btn.btn-primary', { type: 'submit' }, 'Search'), helpButton, exportButton, tools),
    problem,
    unkept,
    help,
  );

  function close() {
    listbox.hidden = true;
    input.setAttribute('aria-expanded', 'false');
    input.removeAttribute('aria-activedescendant');
    active = -1;
  }

  function mark() {
    for (const node of listbox.querySelectorAll('[role="option"]')) {
      const chosen = Number(node.dataset.index) === active;
      node.setAttribute('aria-selected', String(chosen));
      if (chosen) {
        input.setAttribute('aria-activedescendant', node.id);
        node.scrollIntoView({ block: 'nearest' });
      }
    }
    if (active < 0) input.removeAttribute('aria-activedescendant');
  }

  function accept(option) {
    if (option.kind === 'recent') {
      input.value = option.label;
      close();
      submit();
      return;
    }
    const caret = input.selectionStart ?? input.value.length;
    const text = input.value;
    input.value = text.slice(0, option.from) + option.insert + text.slice(caret);
    const at = option.from + option.insert.length;
    input.setSelectionRange(at, at);
    clear.hidden = !input.value;
    pending();
    // A field is followed by its values, when it has some to offer.
    suggest();
  }

  function suggest() {
    const text = input.value;
    const caret = input.selectionStart ?? text.length;
    options = [];
    if (!text.trim()) {
      options = recentOf(list).map((query) => ({ kind: 'recent', label: query }));
    }
    options = options.concat(suggestionsFor(schema, text, caret)).slice(0, 40);
    active = -1;
    if (!options.length) {
      close();
      return;
    }

    const nodes = [];
    let group = null;
    options.forEach((option, index) => {
      const heading = option.kind === 'recent' ? 'Recent searches' : option.kind === 'field' ? 'Fields' : option.kind === 'value' ? `Values of ${option.note}` : 'Join with';
      if (heading !== group) {
        group = heading;
        nodes.push(h('li.kql-group', { role: 'presentation' }, heading));
      }
      const node = h(
        'li.kql-option',
        { id: `${id}-option-${index}`, role: 'option', 'aria-selected': 'false', dataset: { index: String(index), kind: option.kind } },
        option.kind === 'recent' ? icon('clock') : null,
        h('span.kql-option-label', option.label),
        option.type ? h('span.tag', TYPE_WORDS[option.type] || option.type) : null,
        option.kind === 'field' && option.note ? h('span.kql-option-note', option.note) : null,
      );
      node.addEventListener('click', () => accept(option));
      nodes.push(node);
    });
    fill(listbox, nodes);
    listbox.hidden = false;
    input.setAttribute('aria-expanded', 'true');
  }

  function ok() {
    problem.hidden = true;
    fill(problem);
    input.removeAttribute('aria-invalid');
  }

  function submit() {
    const query = input.value.trim();
    close();
    ok();
    searched = query;
    // Asked for again, a search the server refused is put to it again.
    refused = null;
    clear.hidden = !query;
    pending();
    remember(list, query);
    onSearch(query);
  }

  form.addEventListener('submit', (event) => {
    event.preventDefault();
    submit();
  });

  // A query that was changed is not yet what the list shows: the Search button says so.
  const pending = () => {
    form.dataset.pending = String(input.value.trim() !== searched);
  };

  input.addEventListener('input', () => {
    clear.hidden = !input.value;
    ok();
    pending();
    suggest();
  });
  input.addEventListener('focus', suggest);
  input.addEventListener('click', () => {
    if (listbox.hidden) suggest();
  });
  input.addEventListener('blur', close);
  input.addEventListener('keydown', (event) => {
    // A key that an input method takes to compose a character is not for the suggestions.
    if (event.isComposing) return;
    if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
      if (listbox.hidden) {
        suggest();
        if (listbox.hidden) return;
      }
      event.preventDefault();
      const step = event.key === 'ArrowDown' ? 1 : -1;
      active = active < 0 ? (step > 0 ? 0 : options.length - 1) : (active + step + options.length) % options.length;
      mark();
    } else if (event.key === 'Enter' && !listbox.hidden && active >= 0) {
      // Enter takes the suggestion that was chosen with the arrows; without one it searches.
      event.preventDefault();
      accept(options[active]);
    } else if (event.key === 'Tab' && !listbox.hidden && active >= 0) {
      event.preventDefault();
      accept(options[active]);
    } else if (event.key === 'Escape' && !listbox.hidden) {
      event.preventDefault();
      close();
    }
  });

  clear.addEventListener('click', () => {
    input.value = '';
    input.focus();
    submit();
    // An empty bar that holds the focus offers what it would on coming into it.
    suggest();
  });

  function drawHelp() {
    // An example goes into the bar to be read and changed; it is searched for when asked.
    const use = (query) =>
      h(
        'button.kql-example',
        {
          type: 'button',
          title: 'Put this in the search bar',
          onclick: () => {
            input.value = query;
            clear.hidden = false;
            ok();
            pending();
            input.focus();
            input.setSelectionRange(query.length, query.length);
            close();
          },
        },
        query,
      );
    fill(
      help,
      h(
        'div.kql-help-cols',
        h(
          'div',
          h('h3', `What ${schema.item}s can be searched by`),
          h(
            'div.table-wrap',
            h(
              'table.table.kql-fields',
              h('thead', h('tr', h('th', { scope: 'col' }, 'Field'), h('th', { scope: 'col' }, 'Holds'), h('th', { scope: 'col' }, 'What it is'))),
              h(
                'tbody',
                schema.fields.map((field) => h('tr', h('td', h('code', field.name)), h('td', h('span.tag', TYPE_WORDS[field.type] || field.type)), h('td', field.about))),
                schema.dynamic ? h('tr', h('td', h('code', `${schema.dynamic.prefix}…`)), h('td', h('span.tag', 'any')), h('td', schema.dynamic.about)) : null,
              ),
            ),
          ),
        ),
        h(
          'div',
          h('h3', 'How to write a search'),
          h('dl.kql-rules', rulesFor(schema).map(([example, rule]) => [h('dt', use(example)), h('dd', rule)])),
          schema.examples.length ? [h('h3', 'Try one'), h('div.kql-examples', schema.examples.map(use))] : null,
        ),
      ),
    );
  }

  helpButton.addEventListener('click', () => {
    const show = help.hidden;
    if (show) drawHelp();
    help.hidden = !show;
    helpButton.setAttribute('aria-expanded', String(show));
  });

  if (exportButton) {
    exportButton.addEventListener('click', () => {
      const sheet = rows();
      if (!sheet || !sheet.rows.length) return;
      const cell = (value) => {
        let plain = value === null || value === undefined ? '' : String(value);
        // A spreadsheet runs a cell that starts like a formula, and what is recorded can
        // hold anything a visitor sent. Text that starts so gets an apostrophe in front,
        // which a spreadsheet shows as the text it is. Numbers are left alone.
        if (typeof value === 'string' && /^[=+\-@\t\r]/.test(plain)) plain = `'${plain}`;
        return /[",\n\r]/.test(plain) ? `"${plain.replace(/"/g, '""')}"` : plain;
      };
      const lines = [sheet.columns.map((column) => cell(column.label)).join(',')];
      for (const row of sheet.rows) lines.push(sheet.columns.map((column) => cell(column.value(row))).join(','));
      const stamp = new Date().toISOString().slice(0, 19).replace(/[:T]/g, '-');
      // The byte order mark tells a spreadsheet that the file is UTF-8.
      download(`observe-${sheet.name}-${stamp}.csv`, 'text/csv;charset=utf-8', `\ufeff${lines.join('\r\n')}\r\n`);
    });
  }

  fieldsOf(list).then((found) => {
    schema = found;
    if (!help.hidden) drawHelp();
    if (document.activeElement === input) suggest();
  });

  return {
    node: form,
    /** The search the reader last asked for. */
    value: () => searched,
    /** The search the page shows: the last one the server could read. */
    shown: () => accepted,
    /** The search as the page's address may keep it: nothing, when it is too long for that. */
    forAddress() {
      const fits = encodeURIComponent(searched).length <= ADDRESS_LIMIT;
      unkept.hidden = fits;
      return fits ? searched : '';
    },
    /** Whether the server has already said that it can't read this search. */
    refuses: (query) => refused !== null && refused === query,
    /** Put a query in the bar without searching. */
    set(query) {
      input.value = query;
      searched = query;
      refused = null;
      clear.hidden = !query;
      pending();
      ok();
    },
    /**
     * Add a test to the search and run it: both the search and the test must hold. After a
     * search the server could not read, the test is added to the one the page shows: the
     * value that was pressed is a value of that list.
     */
    add(field, fieldValue, negate = false) {
      const typed = input.value.trim();
      input.value = kqlAnd(refused !== null && typed === refused ? accepted : typed, kqlTest(field, fieldValue, negate));
      submit();
    },
    /** The server read this search: it is what the page shows now. */
    read(query) {
      accepted = query;
      if (query === searched) {
        refused = null;
        ok();
      }
    },
    /**
     * The server could not read this search: say what is wrong and select where, and say
     * what the page shows instead. The same search is not put to the server again.
     */
    fail(error, query = searched) {
      refused = query;
      const where = error.body && error.body.error;
      let said = error.message;
      if (where && document.activeElement === input && input.value.trim() === query) {
        // The offsets are those of the query as it was sent, without the space around it.
        const lead = input.value.length - input.value.trimStart().length;
        input.setSelectionRange(lead + where.start, lead + where.end);
      } else if (where) {
        // Shown without taking the focus: the part in question, quoted.
        const part = query.slice(where.start, where.end);
        if (part && !said.includes(part)) said = `${said} (at “${part}”)`;
      }
      fill(problem, h('span', said), ' ', h('span.kql-error-then', accepted ? ['The search before it still applies: ', h('code', accepted)] : 'No search applies until this is corrected.'));
      problem.hidden = false;
      input.setAttribute('aria-invalid', 'true');
    },
  };
}

/**
 * What is wrong with a search that is longer than the server reads, in the shape of the
 * server's own complaint, or null. It points at what is over the limit.
 */
export function tooLong(query) {
  const characters = [...query];
  if (characters.length <= QUERY_LIMIT) return null;
  return {
    message: `A search can be ${QUERY_LIMIT} characters long at most. This one is ${characters.length}.`,
    body: { error: { start: characters.slice(0, QUERY_LIMIT).join('').length, end: query.length } },
  };
}

/**
 * Ask the server for the list a bar searches: `ask(query)` sends the request. A search
 * the server can't read is said at the bar and not asked for again until it is changed.
 * The answer is then the list as the last search it could read gives it (the whole list,
 * when there was none): a page is never left empty by a slip in a query, and a page that
 * loads again by itself does not put the complaint back while its reader corrects it.
 */
export async function searching(bar, ask) {
  const wanted = bar.value();
  if (!bar.refuses(wanted)) {
    const long = tooLong(wanted);
    if (long) bar.fail(long, wanted);
    else {
      try {
        const data = await ask(wanted);
        bar.read(wanted);
        return data;
      } catch (error) {
        if (!(error.status === 422 && error.body && error.body.error)) throw error;
        bar.fail(error, wanted);
      }
    }
  }
  return ask(bar.shown());
}

/** The room two filter buttons take beside a value, in pixels. */
const FILTER_ROOM = 56;

/** Put a value's filter buttons beside it, or over its end where there is no room beside it. */
function placeFilter(node) {
  const box = node.getBoundingClientRect();
  const frame = node.closest('.table-wrap');
  const edge = Math.min(document.documentElement.clientWidth, frame ? frame.getBoundingClientRect().right : Infinity);
  node.classList.toggle('is-tight', edge - box.right < FILTER_ROOM);
}

/**
 * A value in a list with two small buttons that come up beside it when it is pointed at,
 * pressed or tapped: search for the rows that have it, or for the rows that don't. The
 * buttons take no room of their own, so a list reads the same with them as without.
 *
 * They are a shortcut for the pointer and stay out of the Tab order, where two stops for
 * every value of every row would bury the list: what they do is write a test into the
 * search bar, which the keyboard reaches directly.
 */
export function withFilter(content, bar, field, value, shown = value) {
  if (value === null || value === undefined || value === '') return content;
  // Whether the press that is under way is the one that brings the buttons up.
  let revealing = false;
  const act = (negate) => (event) => {
    // A press on a button inside a link or a row is not a press on that link or row.
    event.preventDefault();
    event.stopPropagation();
    // On a touch screen the buttons come up with the tap on the value, and where there is
    // no room beside the value they come up over its end: under the finger. The tap that
    // brings them up chooses nothing; the next one does.
    if (revealing) {
      revealing = false;
      return;
    }
    bar.add(field, value, negate);
  };
  const buttons = h(
    'span.cell-filter',
    { 'aria-hidden': 'true' },
    h('button', { type: 'button', tabindex: '-1', title: `Only ${field}: ${shown}`, onclick: act(false) }, icon('plus')),
    h('button', { type: 'button', tabindex: '-1', title: `Leave out ${field}: ${shown}`, onclick: act(true) }, icon('minus')),
  );
  const node = h('span.filterable', { tabindex: '-1' }, content, buttons);
  node.addEventListener('pointerenter', () => placeFilter(node));
  node.addEventListener('focusin', () => placeFilter(node));
  node.addEventListener(
    'pointerdown',
    (event) => {
      revealing = event.pointerType !== 'mouse' && getComputedStyle(buttons).opacity !== '1';
    },
    true,
  );
  return node;
}

/**
 * The search a page starts with: the query in its address, or, for an address from before
 * the lists took queries, the same search written as one. `tests` are the tests such an
 * address asked for in other ways.
 */
export function queryFrom(params, tests = []) {
  const query = params.get('q');
  if (query !== null) return query.trim();
  const parts = tests.filter(Boolean);
  const text = (params.get('search') || '').trim();
  if (text) parts.push(`"${text.replace(/\\/g, '\\\\').replace(/"/g, '\\"')}"`);
  return parts.join(' and ');
}

/** When a list holds more rows than it shows: how many it shows, and a way to see more. */
export function moreRows({ shown, total, most, noun, onMore }) {
  const left = total === null || total === undefined ? null : total - shown;
  if (left !== null && left <= 0) return null;
  const said = left === null ? `Showing the first ${shown} ${noun}.` : `Showing ${shown} of ${total} ${noun}.`;
  if (shown >= most) return h('div.table-foot', h('span', `${said} Narrow the search to see others.`));
  return h('div.table-foot', h('span', said), h('button.btn', { type: 'button', onclick: onMore }, 'Show more'));
}
