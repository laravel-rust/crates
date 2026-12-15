// One error: what it says, how often it happens, who it reaches, and where to look.

import { h, fill } from '../core/dom.js';
import { get, post } from '../core/api.js';
import { live } from '../core/router.js';
import { count, dayTime, plural } from '../core/format.js';
import { rangeWords } from '../core/state.js';
import { timeBars } from '../charts/time.js';
import { chartPanel, facts, notice, panel, stat } from '../ui/parts.js';
import { stateBadge } from './errors.js';
import { entriesTable } from './operation.js';

export function error({ outlet, shell, params }) {
  shell.title([{ label: 'Errors', path: '/errors' }, { label: 'Loading' }]);

  const head = h('div');
  const statsHost = h('div.stats');
  const volume = chartPanel({ title: 'Occurrences', make: (el) => timeBars(el, { format: count }), format: count });
  const entriesHost = h('div');
  const problem = h('p.problem', { role: 'alert', hidden: true });
  let reload = () => {};
  let busy = false;
  let current = null;

  /**
   * While a change is on its way every button rests, so a second press cannot cross it.
   * Otherwise only the one for the state the error is already in does. A button that rests
   * says so and does nothing, and is not disabled: a disabled button gives up the
   * keyboard's focus, and the reader who pressed it would have to find their place again.
   */
  const rest = (resting) => {
    for (const button of head.querySelectorAll('.panel-tools button')) button.setAttribute('aria-disabled', String(resting || button.dataset.state === current));
  };

  /** A press on a button: one that rests does nothing. */
  const press = (button, state) => {
    if (button.getAttribute('aria-disabled') !== 'true') mark(state);
  };

  async function mark(state) {
    if (busy || state === current) return;
    busy = true;
    problem.hidden = true;
    rest(true);
    try {
      await post(`/errors/${encodeURIComponent(params.id)}`, { state });
      reload();
    } catch (failure) {
      let why = failure.message;
      if (failure.status === 419) why = 'your session has expired. Reload the page and try again.';
      else if (!failure.status) why = 'the server could not be reached.';
      problem.textContent = `The state was not changed: ${why}`;
      problem.hidden = false;
      rest(false);
    } finally {
      busy = false;
    }
  }

  fill(outlet, head, problem, statsHost, volume.node, h('section.panel', { 'aria-label': 'Executions it happened in' }, h('div.panel-head', h('div', h('h2', 'Executions it happened in'), h('p', 'Open one to see what led up to it.'))), h('div.panel-flush', entriesHost)));

  let stop = null;
  reload = () => {
    // One loop for the page. After a change of state it loads again, and what is on the
    // page stays there meanwhile: a new loop would put the page out of sight until its
    // first answer, and with it the button the reader has just pressed.
    if (stop) {
      stop.reload();
      return;
    }
    stop = live(
      outlet,
      (signal) => get(`/errors/${encodeURIComponent(params.id)}`, {}, signal),
      (data) => {
        const group = data.error;
        shell.title([{ label: 'Errors', path: '/errors' }, { label: group.message.length > 80 ? `${group.message.slice(0, 77)}...` : group.message }]);

        // All three stay where they are and the one that is already so rests: a second
        // press in the same spot then changes nothing, instead of undoing the first.
        current = group.state;
        const action = (state, label, primary) => h('button.btn', { type: 'button', class: primary && current !== state ? 'btn-primary' : null, 'aria-disabled': String(current === state), dataset: { state }, onclick: (event) => press(event.currentTarget, state) }, label);
        const actions = [action('resolved', 'Mark as resolved', true), action('ignored', 'Ignore'), action('open', 'Open again')];

        fill(
          head,
          panel({
            tools: actions,
            title: 'What it says',
            body: [
              h('p.lead', { style: { 'font-size': 'var(--fs-18)' } }, group.message),
              data.causes.length ? h('p.lead-note', `Caused by: ${data.causes.join(', then ')}.`) : null,
              h(
                'div',
                { style: { 'margin-top': '0.875rem' } },
                facts([
                  ['State', stateBadge(group.state)],
                  ['Type', h('span.mono', group.type)],
                  group.location ? ['Reported at', h('span.mono', group.location)] : null,
                  ['First seen', `${dayTime(group.first_seen, true)}${group.first_release ? `, in release ${group.first_release}` : ''}`],
                  ['Last seen', `${dayTime(group.last_seen, true)}${group.last_release ? `, in release ${group.last_release}` : ''}`],
                ].filter(Boolean)),
              ),
              group.state === 'resolved' ? h('p.lead-note', 'If it is reported again, it opens again by itself.') : null,
            ],
          }),
        );

        fill(
          statsHost,
          stat({ label: `In ${rangeWords(dayTime)}`, value: count(data.count) }),
          stat({ label: 'Ever', value: count(group.total) }),
          stat({ label: 'Signed-in users it reached', value: count(data.users), note: 'in this window' }),
        );
        volume.update({ from: data.from, to: data.to, slot: data.slot, t: data.series.t, series: [{ label: 'Occurrences', color: 'var(--critical)', values: data.series.count }] });
        fill(
          entriesHost,
          entriesTable(data.entries, notice('No execution kept for this window', h('p', `It was reported ${plural(data.count, 'time')} in this window. Single executions are kept for a limited time.`))),
        );
      },
    );
  };
  reload();

  return {
    destroy() {
      stop();
      volume.destroy();
    },
  };
}
