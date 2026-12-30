// Custom wasm loader for fcc.
// Loads fcc_bg.wasm via fetch + WebAssembly.instantiate, then connects
// it to the wasm-bindgen glue code in fcc_bg.js.
// This avoids the browser restriction that ES module scripts must be served
// with a JavaScript MIME type (a .wasm file must be served with
// application/wasm).

let initPromise = null;

function ensureInit() {
  if (initPromise) return initPromise;
  initPromise = (async () => {
    const g = await import('./fcc_bg.js');

    const envImports = {};
    for (const key of Object.keys(g)) {
      if (typeof g[key] === 'function') {
        envImports[key] = g[key];
      }
    }

    const imports = { './fcc_bg.js': envImports };

    const response = await fetch('./fcc_bg.wasm');
    if (!response.ok) {
      throw new Error(`Failed to load fcc_bg.wasm: ${response.status} ${response.statusText}`);
    }
    const bytes = await response.arrayBuffer();
    const instance = await WebAssembly.instantiate(bytes, imports);
    const wasm = instance.exports;

    g.__wbg_set_wasm(wasm);

    return g;
  })();
  return initPromise;
}

async function fcc_version() {
  const g = await ensureInit();
  return g.fcc_version();
}

async function fcc_stdlib() {
  const g = await ensureInit();
  return g.fcc_stdlib();
}

async function fcc_examples() {
  const g = await ensureInit();
  return g.fcc_examples();
}

async function compile_wasm(source, opts, progress_cb) {
  const g = await ensureInit();
  return g.compile_wasm(source, opts, progress_cb);
}

export { compile_wasm, fcc_examples, fcc_stdlib, fcc_version };
