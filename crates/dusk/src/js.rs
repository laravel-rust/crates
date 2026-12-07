//! The JavaScript that runs in the page to find elements and read their state.
//!
//! Each call evaluates one async function in the page. The function finds the helpers below
//! under a symbol on `window`, defining them the first time, and gets the call's arguments as
//! `args`. The helpers follow Dusk's element resolver and WebDriver's element commands.

use serde_json::Value;

/// The helpers, as an expression that evaluates to an object of functions.
const LIBRARY: &str = r#"(() => {
  const ID = /^#[\w\-:]+$/;

  // A candidate is { raw, css }: the selector as the test wrote it, and the selector with the
  // scope's prefix and shortcuts applied. Like Dusk, a plain `#id` is looked up by its id.
  const one = (candidate) => {
    if (ID.test(candidate.raw)) {
      return document.getElementById(candidate.raw.slice(1));
    }
    try {
      return document.querySelector(candidate.css);
    } catch (error) {
      return null;
    }
  };

  const first = (candidates) => {
    for (const candidate of candidates) {
      const element = one(candidate);
      if (element) {
        return element;
      }
    }
    return null;
  };

  const all = (css) => {
    try {
      return Array.from(document.querySelectorAll(css));
    } catch (error) {
      return [];
    }
  };

  const displayed = (element) => {
    if (!element || !element.isConnected) {
      return false;
    }
    if (element.tagName === 'OPTION' || element.tagName === 'OPTGROUP') {
      const select = element.closest('select, datalist');
      return select ? displayed(select) : false;
    }
    if (element.tagName === 'INPUT' && element.type === 'hidden') {
      return false;
    }
    if (typeof element.checkVisibility === 'function' &&
        !element.checkVisibility({ checkOpacity: true, checkVisibilityCSS: true })) {
      return false;
    }
    const rect = element.getBoundingClientRect();
    if (rect.width > 0 && rect.height > 0) {
      return true;
    }
    return Array.from(element.children).some(displayed);
  };

  const text = (element) => {
    if (!displayed(element)) {
      return '';
    }
    return (element.innerText ?? element.textContent ?? '').replace(/ /g, ' ').trim();
  };

  const BOOLEAN = ['allowfullscreen', 'async', 'autofocus', 'autoplay', 'checked', 'controls',
    'default', 'defer', 'disabled', 'formnovalidate', 'hidden', 'indeterminate', 'inert', 'ismap',
    'itemscope', 'loop', 'multiple', 'muted', 'nomodule', 'novalidate', 'open', 'playsinline',
    'readonly', 'required', 'reversed', 'selected'];
  const ALIASES = { class: 'className', readonly: 'readOnly', for: 'htmlFor', tabindex: 'tabIndex' };

  // WebDriver's "get attribute", as Selenium's atom answers it: the state of checkboxes and
  // options, "true" or null for boolean attributes, absolute URLs for links and images, and
  // a property's value where the element has one.
  const attribute = (element, name) => {
    const lower = name.toLowerCase();
    if (lower === 'style') {
      return element.getAttribute('style');
    }
    if ((lower === 'checked' || lower === 'selected') &&
        (element.tagName === 'OPTION' || (element.tagName === 'INPUT' &&
          (element.type === 'checkbox' || element.type === 'radio')))) {
      return (element.tagName === 'OPTION' ? element.selected : element.checked) ? 'true' : null;
    }
    if ((element.tagName === 'A' && lower === 'href') || (element.tagName === 'IMG' && lower === 'src')) {
      return element.hasAttribute(lower) ? element[lower] : null;
    }
    if (BOOLEAN.includes(lower)) {
      const property = ALIASES[lower] || lower;
      const value = element.hasAttribute(lower) || (property in element && element[property] === true);
      return value ? 'true' : null;
    }
    const property = ALIASES[lower] || name;
    if (property in element) {
      const value = element[property];
      if (value !== null && value !== undefined && typeof value !== 'object' && typeof value !== 'function') {
        return String(value);
      }
    }
    return element.getAttribute(name);
  };

  const describe = (element) => {
    if (!element) {
      return 'nothing';
    }
    let description = element.tagName.toLowerCase();
    if (element.id) {
      description += '#' + element.id;
    }
    for (const name of Array.from(element.classList).slice(0, 3)) {
      description += '.' + name;
    }
    return description;
  };

  // The point at the middle of the element's first box, after scrolling it into view, and
  // what covers that point when it isn't the element.
  const point = (element) => {
    if (!displayed(element)) {
      return { hidden: true };
    }
    element.scrollIntoView({ block: 'center', inline: 'center', behavior: 'instant' });
    const box = Array.from(element.getClientRects()).find((rect) => rect.width > 0 && rect.height > 0)
      || element.getBoundingClientRect();
    const left = Math.max(box.left, 0);
    const right = Math.min(box.right, window.innerWidth);
    const top = Math.max(box.top, 0);
    const bottom = Math.min(box.bottom, window.innerHeight);
    const x = Math.floor((left + right) / 2);
    const y = Math.floor((top + bottom) / 2);
    const hit = document.elementFromPoint(x, y);
    if (hit && hit !== element && !element.contains(hit) &&
        !(hit.tagName === 'LABEL' && hit.control === element)) {
      return { x, y, covered: describe(hit) };
    }
    return { x, y };
  };

  const enabled = (element) => !element.matches(':disabled');

  const selected = (element) =>
    element.tagName === 'OPTION' ? element.selected : Boolean(element.checked);

  // The native value setter, which frameworks such as React watch.
  const setValue = (element, value) => {
    const prototype = element instanceof HTMLTextAreaElement ? HTMLTextAreaElement.prototype
      : element instanceof HTMLSelectElement ? HTMLSelectElement.prototype
      : element instanceof HTMLInputElement ? HTMLInputElement.prototype : null;
    const setter = prototype && Object.getOwnPropertyDescriptor(prototype, 'value')?.set;
    if (setter) {
      setter.call(element, value);
    } else {
      element.value = value;
    }
  };

  const changed = (element) => {
    element.dispatchEvent(new Event('input', { bubbles: true }));
    element.dispatchEvent(new Event('change', { bubbles: true }));
  };

  const focus = (element) => {
    if (document.activeElement !== element) {
      element.focus();
    }
    try {
      if (typeof element.value === 'string' && element.setSelectionRange) {
        element.setSelectionRange(element.value.length, element.value.length);
      }
    } catch (error) {
      // Inputs such as email and number have no selection.
    }
  };

  const clear = (element) => {
    element.focus();
    if (element.isContentEditable) {
      element.textContent = '';
    } else {
      setValue(element, '');
    }
    changed(element);
  };

  return { one, first, all, displayed, text, attribute, describe, point, enabled, selected, setValue, changed, focus, clear };
})()"#;

/// The expression that runs `body` in the page with `args`. `body` is the body of an async
/// function that sees the helpers as `dusk` and the arguments as `args`, and returns a value
/// that can be sent as JSON.
pub(crate) fn call(body: &str, args: &Value) -> String {
    format!(
        "(async () => {{\n  const dusk = (window[Symbol.for('laravel-dusk')] ??= {LIBRARY});\n  const args = {args};\n  {body}\n}})()"
    )
}

/// The expression that runs a test's own script as the body of a function, as WebDriver's
/// "execute script" does: `return` gives its value, and a returned promise is awaited.
pub(crate) fn script(script: &str) -> String {
    format!("(async function () {{\n{script}\n}}).call(window)")
}
