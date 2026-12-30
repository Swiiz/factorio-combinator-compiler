// Builds the settings form from docs/ide/settings/*.md.
import { content, t, el } from './content.js';
import { markdown } from './markdown.js';

const FIELD = 'rounded bg-light-surface-container-lowest dark:bg-dark-surface-container-lowest text-light-on-surface dark:text-dark-on-surface border border-light-outline-variant dark:border-dark-outline-variant';
const BUTTON = 'px-gutter-md py-gutter-xs rounded bg-light-surface-container-high dark:bg-dark-surface-container-high border border-light-outline-variant dark:border-dark-outline-variant font-label text-label-sm';
// appearance settings keep the storage keys earlier versions used
const STORE_KEY = { textsize: 'size', contrast: 'hc' };

const parse = (setting, raw) => setting.control === 'toggle' ? raw === 'true'
  : setting.control === 'number' || setting.control === 'stepper' ? Number(raw) : raw;

/** `changed(id)` is called after any change; `step(direction)` handles stepper buttons. */
export function settingsForm(form, store, { changed, step }) {
  const saved = store.get('opts', {});
  const ui = id => {
    const s = content.settings.find(s => s.id === id);
    return store.get(STORE_KEY[id] ?? id, parse(s, s.default));
  };
  const inputs = new Map();

  function control(s) {
    const id = 'set-' + s.id;
    if (s.control === 'stepper') {
      const wrap = el('span', '', { className: 'flex gap-gutter-xs' });
      for (const [d, text, label] of [[-1, 'A−', t('settings.smaller')], [1, 'A+', t('settings.bigger')]]) {
        const b = el('button', text, { type: 'button', className: BUTTON, onclick: () => step(d) });
        b.setAttribute('aria-label', label);
        wrap.append(b);
      }
      return wrap;
    }
    let input;
    if (s.control === 'select') {
      input = el('select', '', { id, className: `w-full font-code text-code-sm px-gutter-sm py-gutter-xs ${FIELD}` });
      input.append(...s.options.map(([value, label]) => el('option', label, { value })));
    } else if (s.control === 'toggle') {
      input = el('input', '', { id, type: 'checkbox', className: `flex-none text-light-primary dark:text-dark-primary focus:ring-0 ${FIELD}` });
    } else {
      input = el('input', '', { id, type: 'number', className: `w-24 flex-none font-code text-code-sm px-gutter-sm py-gutter-xs tabular-nums ${FIELD}` });
      if (s.min !== undefined) input.min = s.min;
      if (s.max !== undefined) input.max = s.max;
    }
    const value = s.group === 'compiler' ? (s.id in saved ? String(saved[s.id]) : s.default) : String(ui(s.id));
    if (s.control === 'toggle') input.checked = value === 'true';
    else input.value = value;
    input.dataset.setting = s.id;
    inputs.set(s.id, input);
    return input;
  }

  for (const group of ['compiler', 'appearance']) {
    const box = el('fieldset', '', { className: 'flex flex-col gap-gutter-md' });
    box.append(el('legend', t('settings.' + group), { className: 'font-label text-label-sm uppercase opacity-70 pb-gutter-sm' }));
    for (const s of content.settings.filter(s => s.group === group)) {
      const row = el('div', '', { className: 'setting' });
      row.dataset.modes = s.modes ?? '';
      const head = el('div', '', { className: s.control === 'select' ? 'flex flex-col gap-gutter-xs' : 'flex items-center justify-between gap-gutter-sm' });
      head.append(el('label', s.label, { htmlFor: 'set-' + s.id, className: 'font-body text-body-md' }), control(s));
      const help = el('p', '', { className: 'setting-help', id: `help-${s.id}` });
      help.innerHTML = markdown(s.summary).replace(/^<p>|<\/p>$/g, '');
      inputs.get(s.id)?.setAttribute('aria-describedby', help.id);
      row.append(head, help);
      if (s.details) {
        const more = el('details');
        const body = el('div', '', { className: 'md' });
        body.innerHTML = markdown(s.details);
        more.append(el('summary', t('settings.more')), body);
        row.append(more);
      }
      if (s.modes === 'multi') row.append(el('p', t('settings.multionly'), { className: 'setting-note' }));
      box.append(row);
    }
    form.append(box);
  }

  const single = () => inputs.get('compiler').value === 'single';
  function sync() {
    for (const [id, input] of inputs) {
      input.disabled = single() && content.settings.find(s => s.id === id).modes === 'multi';
      input.closest('.setting').classList.toggle('off', input.disabled);
    }
  }

  const value = (s, input) => {
    if (s.control === 'toggle') return input.checked;
    if (s.control !== 'number') return input.value;
    const n = Math.trunc(+input.value) || 0;
    return Math.min(s.max === undefined ? Infinity : +s.max, Math.max(+(s.min ?? 0), n));
  };

  form.onsubmit = e => e.preventDefault();
  form.onchange = e => {
    const id = e.target.dataset.setting, s = content.settings.find(s => s.id === id);
    if (!s) return;
    if (s.control === 'number') e.target.value = value(s, e.target);
    if (s.group === 'compiler') {
      store.set('opts', { ...store.get('opts', {}), [id]: value(s, e.target) });
    } else store.set(STORE_KEY[id] ?? id, value(s, e.target));
    sync();
    changed(id);
  };
  sync();

  return {
    ui,
    /** The options object `compile_wasm` expects. */
    options(lang) {
      const opts = { lang };
      for (const s of content.settings.filter(s => s.group === 'compiler')) {
        const input = inputs.get(s.id);
        opts[s.id] = input.disabled ? parse(s, s.default) : value(s, input);
      }
      opts.single = opts.compiler === 'single';
      delete opts.compiler;
      return opts;
    },
  };
}
