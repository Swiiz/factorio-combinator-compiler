import init, { compile_wasm, fcc_stdlib, fcc_version } from './pkg/fcc.js';

// serde-wasm-bindgen returns Maps; turn them into plain objects.
// u128 timings arrive as BigInt, which JSON.stringify rejects.
const plain = v => typeof v === 'bigint' ? Number(v)
  : v instanceof Map ? Object.fromEntries([...v].map(([k, x]) => [k, plain(x)]))
  : Array.isArray(v) ? v.map(plain)
  : v && typeof v === 'object' ? Object.fromEntries(Object.entries(v).map(([k, x]) => [k, plain(x)])) : v;

const ready = init().then(() => postMessage({ type: 'ready', version: fcc_version(), stdlib: fcc_stdlib() }));
ready.catch(e => postMessage({ type: 'fail', error: String(e) }));

onmessage = async ({ data }) => {
  try {
    await ready;
    const result = compile_wasm(data.source, data.opts, (frac, label) => postMessage({ type: 'progress', frac, label }));
    postMessage({ type: 'done', result: plain(result) });
  } catch (e) {
    postMessage({ type: 'fail', error: String(e) });
  }
};
