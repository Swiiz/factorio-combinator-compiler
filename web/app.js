import { expand, setup } from './ide.js';
import { lessons, hint, decode, draw as drawPreview, heavyNotice } from './guide.js';
import { content, t, el } from './content.js';
import { markdown } from './markdown.js';
import { settingsForm } from './settings.js';
import { scrollbars } from './scrollbars.js';
const cache = new Map();
let project, key, ticker, stage = '';
const $ = s => document.querySelector(s);
const store = {
  get: (k, d) => { try { return JSON.parse(localStorage.getItem('fcc.' + k)) ?? d; } catch { return d; } },
  set: (k, v) => { try { localStorage.setItem('fcc.' + k, JSON.stringify(v)); } catch { status(t('status.storage')); } },
};
const status = t => $('#status').textContent = t;
const files = Object.assign(Object.create(null), store.get('files', {}));
const examples = Object.fromEntries(Object.entries(content.examples).map(([name, e]) => [name, e.source]));
const firstExample = 'counter.c' in examples ? 'counter.c' : Object.keys(examples)[0];
let stdlib = '', current, editor, worker, ready = false, busy = false, result, panel = 'Preview', loading = false, started;
let tabs = [], wanted = 'Preview';
const HAS = {
  Preview: () => true,
  Blueprint: r => r?.ok,
  Assembly: r => r?.ok && r.asm,
  Statistics: r => r?.ok,
  Passes: r => r?.ok && r.verbose_events.length,
  Analysis: r => r?.ok,
  Problems: r => r && !r.ok,
};

const source = name => files[name] ?? examples[name] ?? (name === 'stdlib.c' ? stdlib : '');
const persist = () => store.set('files', files);

function open(name) {
  current = name;
  if (!tabs.includes(name)) tabs.push(name);
  loading = true;
  editor.setValue(source(name));
  loading = false;
  monaco.editor.setModelLanguage(editor.getModel(), name.endsWith('.asm') ? 'ini' : 'c');
  editor.updateOptions({ readOnly: name === 'stdlib.c' });
  monaco.editor.setModelMarkers(editor.getModel(), 'fcc', []);
  store.set('last', name);
  if (result && !result.files?.includes(name)) { result = undefined; show(); } // never show another file's build
  draw();
}

function draw() {
  const item = (name, mine) => {
    const li = el('li', '', { tabIndex: 0, className: name === current ? 'on' : '' });
    li.append(el('span', name));
    if (!mine) li.title = content.examples[name]?.description ?? '';
    li.onclick = () => open(name);
    li.onkeydown = e => e.target === li && e.key === 'Enter' && open(name);
    if (mine) for (const [icon, title, fn] of [['✎', t('files.rename'), rename], ['✕', t('files.delete'), remove]])
      li.append(el('button', icon, { title, onclick: e => { e.stopPropagation(); fn(name); } }));
    return li;
  };
  $('#mine').replaceChildren(...Object.keys(files).sort().map(n => item(n, true)));
  $('#examples').replaceChildren(...Object.keys(examples).filter(n => !(n in files)).map(n => item(n)));
  $('#lib').replaceChildren(item('stdlib.c'));
  $('#tabs').replaceChildren(...tabs.map(n => {
    const b = el('button', n, { className: n === current ? 'on' : '', title: t('tabs.close', { name: n }) });
    const x = el('span', '×', { className: 'tab-x' });
    if (tabs.length > 1) b.append(x);
    const close = () => {
      if (tabs.length < 2) return;
      tabs = tabs.filter(t => t !== n);
      n === current ? open(tabs.at(-1)) : draw();
    };
    b.onclick = e => e.target === x ? close() : open(n);
    b.onauxclick = e => e.button === 1 && close();
    b.onkeydown = e => e.key === 'Delete' && close();
    return b;
  }));
}

function ask(title, initial) {
  const name = prompt(title, initial)?.trim();
  if (!name) return;
  if (name === 'stdlib.c' || name in files) return void status(t('status.exists', { name }));
  return name;
}
function create(name, text) { files[name] = text; persist(); open(name); }
function rename(old) {
  const name = ask(t('dialog.rename'), old);
  if (!name) return;
  files[name] = files[old]; delete files[old]; persist();
  tabs = tabs.map(t => t === old ? name : t);
  open(current === old ? name : current);
}
function remove(name) {
  if (!confirm(t('dialog.delete', { name }))) return;
  delete files[name]; persist();
  tabs = tabs.filter(t => t !== name || name in examples);
  open(current === name ? tabs.at(-1) ?? firstExample : current);
}

function save(name, text) {
  const a = el('a', '', { href: URL.createObjectURL(new Blob([text])), download: name });
  a.click();
  setTimeout(() => URL.revokeObjectURL(a.href), 1000);
}

function output() {
  if (!result) return '';
  if (panel === 'Problems') {
    if (result.ok) return t('output.noproblems');
    const tip = hint(result.error);
    return result.error + (tip ? '\n\n' + t('output.tip', { tip }) : '');
  }
  if (!result.ok) return t('output.failed');
  if (panel === 'Blueprint' || panel === 'Preview') return result.blueprint;
  if (panel === 'Assembly') return result.asm;
  if (panel === 'Statistics') return statistics().map(([k, v]) => `${k.padEnd(28)}${v}`).join('\n');
  if (panel === 'Passes') return result.verbose_events.map(e => `[${e.elapsed_ms} ms] ${e.pass}: ${e.detail} ${e.metrics.map(m => `${m.label}=${m.value}`).join(' ')}`).join('\n') || t('output.nopasses');
  return JSON.stringify({ blueprint: result.blueprint_analysis, machine: result.machine_analysis, timeline: result.pass_timeline }, null, 2);
}
const statistics = () => [[t('stats.combinators'), result.combinators], [t('stats.bundles'), result.bundles], [t('stats.signals'), result.signals], ...Object.entries(result.stats)];
function updateTabs() {
  const smart = settings.ui('smart');
  for (const b of $('#ptabs').children) {
    b.hidden = smart && !HAS[b.dataset.tab](result);
    b.classList.toggle('alert', smart && b.dataset.tab === 'Problems' && !!HAS.Problems(result));
  }
}
function notice() {
  const lines = [];
  if (result?.ok && result.stats['single.fallback']) lines.push(t('notice.fallback', { reason: result.stats['single.fallback'] }));
  if (result?.ok && result.stats['qualities.auto']) lines.push(t('notice.qualities'));
  $('#notice').replaceChildren(...lines.map(l => el('p', l)));
  $('#notice').hidden = !lines.length;
}
const approved = new WeakSet(); // results whose large preview the user asked for
function showPreview(out) {
  const mine = result, current = () => panel === 'Preview' && result === mine;
  decode(mine.blueprint).then(scene => {
    if (!current()) return;
    const limit = settings.ui('preview_limit');
    if (limit && scene.list.length > limit && !approved.has(mine)) {
      return out.replaceChildren(heavyNotice(scene, {
        show: () => { approved.add(mine); show('Preview'); },
        text: () => { wanted = 'Blueprint'; show('Blueprint'); },
      }));
    }
    out.textContent = t('preview.drawing');
    // let "Drawing…" paint before the main thread is busy
    requestAnimationFrame(() => setTimeout(() => {
      if (!current()) return;
      const box = document.createElement('div');
      drawPreview(scene, box);
      out.replaceChildren(...box.childNodes);
    }));
  }).catch(e => { if (current()) out.textContent = t('preview.failed', { error: e.message }); });
}
function show(name = panel) {
  updateTabs();
  const tabButtons = [...$('#ptabs').children];
  panel = tabButtons.some(b => b.dataset.tab === name && !b.hidden) ? name : 'Preview';
  for (const b of tabButtons) {
    const on = b.dataset.tab === panel;
    b.classList.toggle('on', on); b.setAttribute('aria-selected', on); b.tabIndex = on ? 0 : -1;
    if (on) { const strip = $('#ptabs'), l = b.offsetLeft - strip.offsetLeft; if (l < strip.scrollLeft || l + b.offsetWidth > strip.scrollLeft + strip.clientWidth) strip.scrollLeft = l; }
  }
  $('#status-led').style.backgroundColor = HAS.Problems(result) ? '#D9433B' : '';
  $('#bp').hidden = !result?.ok;
  $('#copy').disabled = $('#dl').disabled = !result;
  notice();
  const out = $('#out');
  out.scrollTop = 0;
  if (!result) return void (out.textContent = busy ? t('output.compiling') : t('output.empty'));
  if (panel === 'Preview' && result.ok) { out.textContent = t('preview.drawing'); return showPreview(out); }
  out.textContent = output();
  const card = 'min-w-0 p-gutter-md rounded bg-light-surface-container dark:bg-dark-surface-container border border-light-outline-variant dark:border-dark-outline-variant';
  if (result.ok && (panel === 'Statistics' || panel === 'Passes')) {
    const rows = panel === 'Passes' ? result.verbose_events.map(e => [e.pass, `[${e.elapsed_ms} ms] ${e.detail}`]) : statistics();
    if (rows.length) out.replaceChildren(...rows.map(([k, v]) => {
      const a = el('article', '', { className: card + ' mb-gutter-sm' });
      a.append(el('div', k, { className: 'font-label text-label-sm opacity-70' }), el('div', v, { className: panel === 'Passes' ? '' : 'font-headline text-headline-lg' }));
      return a;
    }));
  }
}

function boot() {
  worker?.terminate();
  ready = false;
  worker = new Worker('./pkg/worker.js', { type: 'module' });
  worker.onerror = () => finish(t('status.loadfail.hint'));
  worker.onmessage = ({ data }) => {
    if (data.type === 'ready') {
      const first = !stdlib;
      ({ stdlib } = data); ready = true;
      $('#ver').textContent = 'fcc ' + data.version;
      status(t('status.ready'));
      if (first) restore().then(() => { compile(); if (!store.get('seen')) { store.set('seen', true); learn(); } });
    } else if (data.type === 'progress') {
      $('#bar').value = data.frac; stage = data.label; chip(data.label.split(':')[0]);
    } else if (data.type === 'fail') {
      const crashed = ready; // a failure before "ready" would only repeat: do not restart
      result = { ok: false, error: data.error, files: [current] };
      finish(crashed ? t('status.crashed') : t('status.loadfail')); show('Problems');
      if (crashed) boot();
    } else {
      if (cache.size > 20) cache.delete(cache.keys().next().value);
      cache.set(key, data.result);
      done(data.result);
    }
  };
}
function done(r, cached) {
  // The user moved to an unrelated file while this was building.
  if (r.ok && !project.files.includes(current)) { finish(t('status.switched')); return show(); }
  result = { ...r, files: project.files };
  finish(r.ok ? t(cached ? 'status.cached' : 'status.built', { seconds: ((performance.now() - started) / 1000).toFixed(2), combinators: r.combinators }) : t('status.failed'));
  const at = project.map[(+r.error.match(/line (\d+)/i)?.[1]) - 1];
  if (at) {
    if (at.file !== current) open(at.file);
    monaco.editor.setModelMarkers(editor.getModel(), 'fcc', [{ startLineNumber: at.line, endLineNumber: at.line, startColumn: 1, endColumn: 999, message: r.error, severity: 8 }]);
    editor.revealLineInCenter(at.line);
  }
  show(r.ok ? (wanted === 'Problems' ? 'Preview' : wanted) : 'Problems');
}
let step;
// one chip per pass, timed from the worker's progress messages
function chip(name) {
  if (step?.name === name) return;
  if (step) { step.li.className = 'done'; step.li.textContent = `${step.name} ${Math.round(performance.now() - step.at)} ms`; }
  step = name && { name, at: performance.now(), li: el('li', name, { className: 'run' }) };
  if (step) { $('#stages').prepend(step.li); }
}
function finish(message) {
  chip();
  if (started) $('#stagetime').textContent = `${((performance.now() - started) / 1000).toFixed(2)} s`;
  clearInterval(ticker);
  $('#status').setAttribute('aria-live', 'polite');
  busy = false; $('#stop').hidden = true; $('#run').disabled = false; $('#bar').value = 0; status(message);
}
function compile() {
  if (!ready || busy) return;
  const opts = settings.options(current.endsWith('.asm') ? 'asm' : 'c');
  busy = true; started = performance.now(); $('#stop').hidden = false; $('#run').disabled = true;
  monaco.editor.setModelMarkers(editor.getModel(), 'fcc', []);
  project = expand(current, n => n === current ? editor.getValue() : source(n));
  key = JSON.stringify([project.source, opts]);
  if (cache.has(key)) return done(cache.get(key), true);
  stage = t('status.starting');
  $('#stages').replaceChildren();
  $('#status').setAttribute('aria-live', 'off');
  const tick = () => status(`${stage} · ${((performance.now() - started) / 1000).toFixed(1)} s`);
  tick(); ticker = setInterval(tick, 200);
  if (!result) show();
  worker.postMessage({ source: project.source, opts });
}

const b64 = bytes => btoa(Array.from(bytes, c => String.fromCharCode(c)).join(''));
const pipe = async (data, stream) => new Uint8Array(await new Response(new Blob([data]).stream().pipeThrough(stream)).arrayBuffer());
async function share() {
  const data = await pipe(JSON.stringify([current, editor.getValue()]), new CompressionStream('gzip'));
  history.replaceState(null, '', '#' + b64(data));
  try { await navigator.clipboard.writeText(location.href); status(t('status.share')); }
  catch { status(t('status.share.manual')); }
}
async function restore() {
  if (location.hash.length > 1) try {
    const bytes = Uint8Array.from(atob(location.hash.slice(1)), c => c.charCodeAt(0));
    let [name, text] = JSON.parse(new TextDecoder().decode(await pipe(bytes, new DecompressionStream('gzip'))));
    history.replaceState(null, '', location.pathname);
    while (name in files && files[name] !== text || name === 'stdlib.c') name = 'shared-' + name;
    return create(name, text);
  } catch { status(t('status.share.bad')); }
  const last = store.get('last');
  open(last && (last in files || last in examples) ? last : firstExample);
}

function theme(light) {
  document.documentElement.classList.toggle('dark', !light);
  $('#theme-icon').textContent = light ? 'dark_mode' : 'light_mode';
  monaco.editor.setTheme(light ? 'fcc-light' : 'fcc');
  store.set('light', light);
  look();
}

const noEditor = () => status(t('status.noeditor'));
if (!window.require) { noEditor(); throw new Error('Monaco loader is unavailable'); }
require.config({ paths: { vs: 'https://cdn.jsdelivr.net/npm/monaco-editor@0.52.2/min/vs' } });
require(['vs/editor/editor.main'], () => {
  $('#editor').textContent = '';
  monaco.editor.defineTheme('fcc', { base: 'vs-dark', inherit: true, rules: [], colors: { 'editor.background': '#0f0f0f' } });
  monaco.editor.defineTheme('fcc-light', { base: 'vs', inherit: true, rules: [], colors: { 'editor.background': '#ffffff', 'editor.foreground': '#1b2431', 'editorLineNumber.foreground': '#98a2b3', 'editorLineNumber.activeForeground': '#1b2431', 'editor.lineHighlightBackground': '#f4f6fa', 'editor.lineHighlightBorder': '#00000000', 'editor.selectionBackground': '#cfe0fb', 'editorIndentGuide.background1': '#e6eaf0' } });
  editor = monaco.editor.create($('#editor'), { fontFamily: 'JetBrains Mono, Consolas, monospace', automaticLayout: true, fontSize: 13, minimap: { enabled: innerWidth > 900 }, scrollbar: { verticalScrollbarSize: 10, horizontalScrollbarSize: 10, useShadows: false }, overviewRulerBorder: false });
  theme(!document.documentElement.classList.contains('dark'));
  editor.onDidChangeModelContent(() => {
    if (loading || current === 'stdlib.c') return;
    if (!(current in files) && current in examples) { // never shadow an example: fork it
      let n = 'my-' + current;
      while (n in files) n = 'my-' + n;
      tabs = tabs.map(t => t === current ? n : t); current = n; store.set('last', n);
    }
    const added = !(current in files);
    if (added) { project?.files.push(current); result?.files?.push(current); }
    files[current] = editor.getValue(); persist();
    if (added) draw();
  });
  editor.onDidChangeCursorPosition(e => $('#pos').textContent = t('footer.position', { line: e.position.lineNumber, column: e.position.column }));
  $('#pos').textContent = t('footer.position', { line: 1, column: 1 });
  const commands = [
    [t('run.label'), compile, monaco.KeyMod.CtrlCmd | monaco.KeyCode.Enter],
    [t('command.save'), () => save(current, editor.getValue()), monaco.KeyMod.CtrlCmd | monaco.KeyCode.KeyS],
    [t('command.new'), () => $('#new').click()], [t('command.share'), share], [t('command.theme'), () => $('#theme').click()],
  ];
  commands.forEach(([label, run, key], i) => editor.addAction({ id: 'fcc' + i, label, run, keybindings: key ? [key] : [] }));
  setup(monaco, { editor, open, current: () => current, get: source });
  boot();
}, noEditor);

const settings = settingsForm($('#opts'), store, {
  changed: id => {
    if (id === 'stages') stagesView();
    if (id === 'contrast') look();
    if (id === 'smart' || id === 'preview_limit') show();
  },
  step: d => resize(2 * d),
});
for (const name of ['Preview', 'Blueprint', 'Assembly', 'Statistics', 'Passes', 'Analysis', 'Problems']) {
  const b = el('button', t('tab.' + name.toLowerCase()), { className: name === panel ? 'on' : '', onclick: () => { wanted = name; show(name); if (name === 'Preview' && !result) compile(); } });
  b.dataset.tab = name;
  $('#ptabs').append(b);
}
function openPage(page) {
  $('#modal-page-title').textContent = page.title;
  $('#page-body').innerHTML = markdown(page.body);
  $('#modal-page').showModal();
  $('#page-body').scrollTop = 0;
}
$('#btn-close-page').onclick = () => $('#modal-page').close();
$('#docs').replaceChildren(...content.pages.map(page => {
  const b = el('button', '', { type: 'button', className: 'doc-link', onclick: () => openPage(page) });
  b.append(el('strong', page.title), el('span', page.summary));
  return b;
}));
const learn = () => lessons((name, code) => {
  let n = name;
  for (let i = 2; n in files && files[n] !== code; i++) n = name.replace('.c', `-${i}.c`);
  create(n, code); compile();
});
$('#learn').onclick = learn;
$('#bp').onclick = () => navigator.clipboard.writeText(result.blueprint).then(() => status(t('status.bp')), () => status(t('status.bp.blocked')));
const look = () => {
  const size = settings.ui('textsize'), hc = settings.ui('contrast'), light = !document.documentElement.classList.contains('dark');
  for (const x of document.querySelectorAll('#app-shell > header, #app-shell > section, aside, #panel, footer')) x.style.zoom = size / 14;
  document.documentElement.classList.toggle('hc', hc);
  if (editor) { editor.updateOptions({ fontSize: size }); monaco.editor.setTheme(hc ? (light ? 'hc-light' : 'hc-black') : light ? 'fcc-light' : 'fcc'); }
};
const resize = d => { store.set('size', Math.max(12, Math.min(28, settings.ui('textsize') + d))); look(); };
$('#ptabs').setAttribute('role', 'tablist');
for (const b of $('#ptabs').children) b.setAttribute('role', 'tab');
$('#ptabs').onkeydown = e => {
  const t = [...$('#ptabs').children].filter(b => !b.hidden), step = { ArrowRight: 1, ArrowLeft: -1 }[e.key];
  if (!step) return;
  const next = t[(t.indexOf(e.target) + step + t.length) % t.length];
  next.focus(); next.click();
};
const widen = w => $('#panel').style.width = Math.max(260, Math.min(innerWidth - 480, w)) + 'px';
$('#split').onkeydown = e => {
  const d = { ArrowLeft: 30, ArrowRight: -30 }[e.key];
  if (d) { e.preventDefault(); widen($('#panel').offsetWidth + d); }
};
function drawer(open) {
  document.body.classList.toggle('nobar', !open);
  $('#collapse').setAttribute('aria-expanded', open);
  $('#collapse').setAttribute('aria-label', open ? t('drawer.collapse') : t('drawer.expand'));
  $('#sidebar-collapse-icon').textContent = open ? 'left_panel_close' : 'left_panel_open';
  store.set('drawer', open);
}
const closed = () => document.body.classList.contains('nobar');
$('#collapse').onclick = () => drawer(closed());
$('#btn-hide-drawer').onclick = () => { drawer(false); $('#collapse').focus(); };
// capture phase, so the shortcut also works while the code editor has focus
addEventListener('keydown', e => { if ((e.ctrlKey || e.metaKey) && !e.shiftKey && !e.altKey && e.key.toLowerCase() === 'b') { e.preventDefault(); e.stopPropagation(); drawer(closed()); } }, true);
drawer(store.get('drawer', true));
$('#run').onclick = compile;
$('#stop').onclick = () => { finish(t('status.stopped')); boot(); show(); };
$('#new').onclick = () => { const n = ask(t('dialog.new'), 'main.c'); if (n) create(n, n.endsWith('.asm') ? '' : 'int main() {\n}\n'); };
$('#open').onclick = () => $('#upload').click();
$('#upload').onchange = async e => { for (const f of e.target.files) await add(f); e.target.value = ''; };
async function add(f) {
  if (!stdlib) return;
  let name = f.name;
  while (name in files || name === 'stdlib.c') name = 'copy-' + name;
  create(name, await f.text());
}
ondragover = e => e.preventDefault();
addEventListener('drop', async e => { e.preventDefault(); e.stopPropagation(); for (const f of e.dataTransfer.files) await add(f); }, true);
$('#save').onclick = () => save(current, editor.getValue());
$('#share').onclick = share;
$('#theme').onclick = () => theme(document.documentElement.classList.contains('dark'));
$('#palette').onclick = () => {
  const d = $('#modal-commands');
  const button = (label, run) => el('button', label, { type: 'button', className: 'text-left px-gutter-md py-gutter-sm rounded hover:bg-light-surface-container-high dark:hover:bg-dark-surface-container-high', onclick: () => { d.close(); run(); } });
  const actions = [['command.run', '#run'], ['command.bp', '#bp'], ['command.new', '#new'], ['command.share', '#share'], ['command.learn', '#learn'], ['command.theme', '#theme'], ['command.stages', '#stages-toggle']];
  $('#commands-list').replaceChildren(
    ...actions.filter(([, id]) => !$(id).hidden && !$(id).closest('[hidden]')).map(([key, id]) => button(t(key), () => $(id).click())),
    ...content.pages.map(page => button(t('command.page', { title: page.title }), () => openPage(page))));
  d.showModal();
};
$('#btn-close-commands').onclick = () => $('#modal-commands').close();
addEventListener('keydown', e => { if (e.key === 'F1') { e.preventDefault(); $('#palette').click(); } });
$('#copy').onclick = () => navigator.clipboard.writeText(output()).then(() => status(t('status.copied')), () => status(t('status.blocked')));
$('#dl').onclick = () => result && save(current.replace(/\.\w+$/, '') + '.' + panel.toLowerCase() + '.txt', output());
const rail = [...document.querySelectorAll('.nav-rail-btn')], onClass = rail[0].className, offClass = rail[1].className;
for (const b of rail) b.onclick = () => {
  drawer(true);
  $('#drawer-title').textContent = t({ files: 'drawer.files', opts: 'drawer.settings', docs: 'drawer.docs' }[b.dataset.view]);
  for (const x of rail) x.className = x === b ? onClass : offClass;
  for (const s of ['files', 'opts', 'docs']) $('#' + s).hidden = s !== b.dataset.view;
};
$('#split').onpointerdown = e => {
  e.target.setPointerCapture(e.pointerId);
  e.target.onpointermove = m => widen($('#panel').getBoundingClientRect().right - m.clientX);
  e.target.onpointerup = () => e.target.onpointermove = null;
};

function stagesView() {
  const open = !store.get('collapsed', false);
  $('#pipeline').hidden = !settings.ui('stages');
  $('#pipeline').classList.toggle('collapsed', !open);
  $('#stages-toggle').setAttribute('aria-expanded', open);
  $('#stages-icon').textContent = open ? 'expand_more' : 'chevron_right';
}
$('#stages-toggle').onclick = () => { store.set('collapsed', !store.get('collapsed', false)); stagesView(); };
stagesView();
show();
scrollbars();

for (const strip of document.querySelectorAll('#stages, #tabs, #ptabs')) strip.addEventListener('wheel', e => {
  if (strip.scrollWidth <= strip.clientWidth || Math.abs(e.deltaX) > Math.abs(e.deltaY)) return;
  e.preventDefault(); strip.scrollLeft += e.deltaY;
}, { passive: false });
