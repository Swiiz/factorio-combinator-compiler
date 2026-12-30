// Editor intelligence and multi-file projects. Regex-based index, not a full C parser.
const KEYS = 'int void if else for while do break continue return tick wire halt'.split(' ');
const INC = /^\s*#\s*include\s+"([^"]+)"/;
const blank = t => t.replace(/\/\*[\s\S]*?\*\/|\/\/.*|"(?:\\.|[^"\\\n])*"/g, m => m.replace(/[^\n]/g, ' '));
const resolve = (from, to) => new URL(to, 'file:///' + from).pathname.slice(1);

// Inline #include "file" (each once). map[i] = origin of output line i + 1.
export function expand(name, get, seen = new Set(), out = [], map = []) {
  seen.add(name);
  get(name).split('\n').forEach((line, i) => {
    const inc = line.match(INC)?.[1], path = inc && resolve(name, inc);
    if (path && get(path)) { if (!seen.has(path)) expand(path, get, seen, out, map); }
    else { out.push(line); map.push({ file: name, line: i + 1 }); }
  });
  return { source: out.join('\n'), map, files: [...seen] };
}

function index(file, text) {
  const code = blank(text), lines = text.split('\n'), out = [];
  const re = /^[ \t]*#[ \t]*define[ \t]+(\w+).*|\b((?:(?:unsigned|static|const|int|void|char|long|short|bool)\b[\s*]*|struct\s+\w+[\s*]+)+)(\w+)(\s*\([^;{)]*\))?/gm;
  for (const m of code.matchAll(re)) {
    const name = m[1] || m[3], at = m.index + m[0].indexOf(name, m[1] ? 0 : m[2].length);
    const before = code.slice(0, at).split('\n'), line = before.length, doc = [];
    for (let i = line - 2; i >= 0 && /^\s*(\/\/|\/?\*)/.test(lines[i]); i--) doc.unshift(lines[i].replace(/^\s*[/*]+\s?|\*\/\s*$/g, ''));
    const trail = lines[line - 1].match(/\/\/\s*(.*)/)?.[1];
    out.push({ name, file, line, col: before.at(-1).length + 1, kind: m[4] ? 'Function' : m[1] ? 'Constant' : 'Variable',
      sig: (m[1] ? m[0] : m[2] + name + (m[4] || '')).trim().replace(/\s+/g, ' '), params: m[4]?.trim().slice(1, -1), doc: doc.join('\n') || trail || '' });
  }
  return out;
}

export function setup(monaco, { current, get, open, editor }) {
  const uri = f => monaco.Uri.parse('file:///' + f);
  const fileOf = model => model === editor.getModel() ? current() : model.uri.path.slice(1);
  const symbols = model => {
    const file = fileOf(model), project = expand(file, get).files;
    return [...new Set([...project, 'stdlib.c'])].flatMap(f => index(f, f === file ? model.getValue() : get(f)));
  };
  // Nearest declaration above the cursor in this file, else the first one anywhere in the project.
  const find = (model, name, line) => {
    const all = symbols(model).filter(s => s.name === name);
    return all.findLast(s => s.file === fileOf(model) && s.line <= line) || all[0];
  };
  const docs = s => [{ value: '```c\n' + s.sig + '\n```' }, { value: (s.doc ? s.doc + '\n\n' : '') + `*${s.file}:${s.line}*` }];

  monaco.languages.registerHoverProvider('c', { provideHover(model, pos) {
    const w = model.getWordAtPosition(pos), s = w && find(model, w.word, pos.lineNumber);
    return s && { contents: docs(s) };
  } });
  monaco.languages.registerDefinitionProvider('c', { provideDefinition(model, pos) {
    const w = model.getWordAtPosition(pos), s = w && find(model, w.word, pos.lineNumber);
    if (!s) return;
    let target = model;
    if (s.file !== fileOf(model)) {
      target = monaco.editor.getModel(uri(s.file)) || monaco.editor.createModel('', 'c', uri(s.file));
      target.setValue(get(s.file));
    }
    return { uri: target.uri, range: new monaco.Range(s.line, s.col, s.line, s.col + s.name.length) };
  } });
  monaco.editor.registerEditorOpener({ openCodeEditor(_, resource, at) {
    open(resource.path.slice(1));
    editor.setPosition({ lineNumber: at.startLineNumber, column: at.startColumn });
    editor.revealLineInCenter(at.startLineNumber); editor.focus();
    return true;
  } });
  monaco.languages.registerCompletionItemProvider('c', { provideCompletionItems(model, pos) {
    const w = model.getWordUntilPosition(pos), K = monaco.languages.CompletionItemKind;
    const range = new monaco.Range(pos.lineNumber, w.startColumn, pos.lineNumber, w.endColumn);
    const seen = new Map(symbols(model).map(s => [s.name, { label: s.name, kind: K[s.kind], detail: s.sig, documentation: s.doc, insertText: s.name, range }]));
    for (const k of KEYS) seen.set(k, { label: k, kind: K.Keyword, insertText: k, range });
    return { suggestions: [...seen.values()] };
  } });
  monaco.languages.registerSignatureHelpProvider('c', { signatureHelpTriggerCharacters: ['(', ','], provideSignatureHelp(model, pos) {
    const text = blank(model.getValueInRange(new monaco.Range(1, 1, pos.lineNumber, pos.column)));
    let depth = 0, arg = 0, i = text.length - 1;
    for (; i >= 0; i--) {
      const c = text[i];
      if (c === ')') depth++;
      else if (c === '(') { if (!depth) break; depth--; }
      else if (c === ',' && !depth) arg++;
      else if (c === ';' || c === '{') return;
    }
    const name = text.slice(0, Math.max(i, 0)).match(/(\w+)\s*$/)?.[1], s = name && find(model, name, pos.lineNumber);
    if (!s || s.params === undefined) return;
    return { dispose() {}, value: { activeSignature: 0, activeParameter: arg, signatures: [{ label: s.sig, documentation: s.doc, parameters: s.params.split(',').map(p => ({ label: p.trim() })) }] } };
  } });
}
