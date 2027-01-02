// Custom wasm loader for fcc.
// Delegates to wasm-bindgen's generated fcc_bg.js, which handles fetching
// fcc_bg_bg.wasm via import.meta.url (correctly resolved relative to
// fcc_bg.js's location in pkg/).

import __wbg_init, { compile_wasm, fcc_stdlib, fcc_version } from './fcc_bg.js';

let initPromise = null;

function ensureInit() {
  if (initPromise) return initPromise;
  initPromise = __wbg_init();
  return initPromise;
}

export { compile_wasm, fcc_stdlib, fcc_version };
export default ensureInit;
