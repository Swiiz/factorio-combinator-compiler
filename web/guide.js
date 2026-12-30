// Lessons, error hints and the blueprint preview. Their text lives in docs/ide.
import { content, t, el } from './content.js';
import { markdown } from './markdown.js';

const HINTS = content.hints.map(([pattern, text]) => [new RegExp(pattern, 'i'), text]);
export const hint = error => HINTS.find(h => h[0].test(error))?.[1];

export function lessons(start) {
  const d = document.querySelector('#modal-lessons');
  d.querySelector('#lessons-grid').replaceChildren(...content.lessons.map((lesson, i) => {
    const b = el('button', '', { type: 'button', className: 'text-left p-gutter-md rounded bg-light-surface-container-high dark:bg-dark-surface-container-high border border-light-outline-variant dark:border-dark-outline-variant hover:border-light-primary dark:hover:border-dark-primary flex flex-col gap-gutter-xs' });
    const title = el('span', `${i + 1}. ${lesson.title}`, { className: 'font-title text-title-md' });
    b.append(title, el('span', lesson.summary, { className: 'text-body-sm opacity-80' }));
    if (lesson.notes) { const notes = el('span', '', { className: 'md text-body-sm opacity-70' }); notes.innerHTML = markdown(lesson.notes); b.append(notes); }
    b.onclick = () => { d.close(); start(lesson.id + '.c', lesson.code); };
    return b;
  }));
  d.querySelector('#lessons-factorio').innerHTML = markdown(content.factorio);
  d.querySelector('#lessons-cheat').innerHTML = markdown(content.cheatsheet);
  for (const id of ['#btn-close-lessons', '#btn-close-lessons-footer']) d.querySelector(id).onclick = () => d.close();
  d.showModal();
}

// Blueprint string = version byte + base64(zlib(JSON)).
export async function decode(text) {
  const bytes = Uint8Array.from(atob(text.slice(1)), c => c.charCodeAt(0));
  const json = await new Response(new Blob([bytes]).stream().pipeThrough(new DecompressionStream('deflate'))).json();
  return { list: json.blueprint?.entities || [], wires: json.blueprint?.wires || [] };
}

/** The question shown instead of a preview that would be slow to draw. */
export function heavyNotice({ list, wires }, { show, text }) {
  const box = el('div', '', { className: 'heavy' });
  const buttons = el('div', '', { className: 'flex flex-wrap gap-gutter-sm' });
  buttons.append(el('button', t('preview.heavy.show'), { type: 'button', className: 'primary', onclick: show }),
    el('button', t('preview.heavy.blueprint'), { type: 'button', onclick: text }));
  box.append(el('h3', t('preview.heavy.title'), { className: 'font-headline text-headline-md' }),
    el('p', t('preview.heavy.body', { entities: list.length, wires: wires.length })),
    el('p', t('preview.heavy.setting'), { className: 'opacity-70' }), buttons);
  return box;
}

export function draw({ list, wires: links }, host) {
  if (!list.length) return void (host.textContent = t('preview.nothing'));
  const xs = list.map(e => e.position.x), ys = list.map(e => e.position.y);
  const x0 = xs.reduce((a, b) => Math.min(a, b)) - 1, y0 = ys.reduce((a, b) => Math.min(a, b)) - 1;
  const esc = t => String(t).replace(/[&<>"']/g, c => `&#${c.charCodeAt(0)};`);
  const S = 56, kinds = [['decider', /decider/, 'decider', '#D9A11E', '&lt;'], ['arithmetic', /arithmetic/, 'arithmetic', '#3B9BD4', '+'], ['constant', /constant/, 'constant', '#E04F44', 'C'], ['lamp', /lamp/, 'lamp', '#F3E76B', '●'], ['other', /./, '', '#8A8A8A', '■']];
  const px = e => (e.position.x - x0) * S, py = e => (e.position.y - y0) * S * .75;
  const W = (xs.reduce((a, b) => Math.max(a, b)) - x0 + 1) * S, H = (ys.reduce((a, b) => Math.max(a, b)) - y0 + 1) * S * .75;
  const byId = new Map(list.map(e => [e.entity_number, e]));
  const wires = links.map(([f, side, t]) => {
    const p = byId.get(f), q = byId.get(t);
    return p && q && side <= 4 ? `<path d="M${px(p)} ${py(p)}L${px(q)} ${py(q)}" fill="none" stroke="${side % 2 ? '#D9433B' : '#2EA043'}" stroke-width="2" class="animate-wire-dash"/>` : '';
  }).join('');
  const parts = list.map((e, i) => {
    const k = kinds.find(k => k[1].test(e.name)), x = px(e), y = py(e);
    return `<g data-i="${i}" tabindex="0" role="button" aria-label="${esc(e.name)}" class="cursor-pointer"><rect class="body" x="${x - 24}" y="${y - 18}" width="48" height="36" rx="3" style="fill:var(--node);stroke:var(--node-edge)" stroke-width="1.5"/><rect x="${x - 20}" y="${y - 14}" width="40" height="5" rx="1" fill="${k[3]}"/><circle cx="${x - 24}" cy="${y}" r="2.2" fill="#D9433B"/><circle cx="${x + 24}" cy="${y}" r="2.2" fill="#2EA043"/><text x="${x}" y="${y + 9}" text-anchor="middle" style="fill:var(--node-text)" font-size="13" font-family="JetBrains Mono">${k[4]}</text></g>`;
  }).join('');
  host.innerHTML = `<div class="flex flex-wrap justify-between gap-gutter-sm mb-gutter-md font-telemetry text-telemetry-sm"><span class="flex gap-gutter-md">${kinds.slice(0, 4).map(k => `<span class="inline-flex items-center gap-gutter-xs"><i class="w-2.5 h-2.5 rounded-sm" style="background:${k[3]}"></i>${esc(t('kind.' + k[0]))}</span>`).join('')}</span><span>${esc(t('preview.total', { count: list.length }))}</span></div>
<div class="p-gutter-lg rounded factorio-blueprint-grid factorio-panel border border-light-outline-variant dark:border-dark-outline-variant bg-light-surface-container dark:bg-dark-surface-container"><div data-scroll class="overflow-auto max-h-[50vh] mb-gutter-md"><svg width="${W}" height="${H}" viewBox="0 0 ${W} ${H}" class="mx-auto">${wires}${parts}</svg></div><pre class="font-code text-code-sm p-gutter-md rounded bg-light-surface-container-lowest dark:bg-dark-surface-container-lowest factorio-panel border border-light-outline-variant dark:border-dark-outline-variant whitespace-pre-wrap"></pre></div>`;
  const pick = g => {
    const e = list[g.dataset.i];
    for (const r of host.querySelectorAll('.body')) r.style.stroke = r.parentNode === g ? 'var(--node-on)' : 'var(--node-edge)';
    host.querySelector('pre').textContent = `${e.name}  (${e.position.x}, ${e.position.y})\n${JSON.stringify(e.control_behavior || {}, null, 2)}`;
  };
  for (const g of host.querySelectorAll('g[data-i]')) { g.onclick = () => pick(g); g.onkeydown = k => k.key === 'Enter' && pick(g); }
  pick(host.querySelector('g[data-i]'));
}
