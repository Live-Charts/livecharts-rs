// What a panic in the wasm engine does through web/lvc-rust-glue.js: the panic traps the instance, the export
// returns its error status with the panic's message as lvc_text, and every later call fails the same way without
// entering the instance. Needs the engine built with the test-only export (feature panic-test):
//   cargo build --release --target wasm32-unknown-unknown -p livecharts-wasm --features panic-test --target-dir target/panic-test
//   node crates/livecharts-wasm/test-glue/trap.mjs target/panic-test/wasm32-unknown-unknown/release/livecharts_wasm.wasm
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import vm from 'node:vm';
import assert from 'node:assert/strict';

const wasm = process.argv[2];
const glue = fileURLToPath(new URL('../web/lvc-rust-glue.js', import.meta.url));
const errors = [];
const world = JSON.stringify({ type: 'FeatureCollection', features: [{ type: 'Feature', properties: { name: 'square' },
  geometry: { type: 'Polygon', coordinates: [[[0, 0], [10, 0], [10, 10], [0, 10], [0, 0]]] } }] });
const M = (globalThis.Module = {
  locateFile: name => (name === 'world.geojson' ? 'world.geojson' : wasm),
  printErr: s => errors.push(s),
  lvcText: { defaultFamily: () => 'sans-serif', metrics: () => [10, -8, 2, 0, 0], shape: () => [], hasFamily: () => false },
});
globalThis.fetch = async url =>
  url === 'world.geojson'
    ? new Response(world)
    : new Response(readFileSync(url), { headers: { 'content-type': 'application/wasm' } });
await new Promise((resolve, reject) => {
  M.onRuntimeInitialized = resolve;
  setTimeout(() => reject(new Error('the engine did not load')), 10000);
  vm.runInThisContext(readFileSync(glue, 'utf8'), { filename: glue });
});

const text = n => String.fromCharCode(...M.HEAPU16.subarray(M._lvc_text() >> 1, (M._lvc_text() >> 1) + n));
const utf16 = s => {
  const p = M._lvc_alloc(s.length * 2);
  for (let i = 0; i < s.length; i++) M.HEAPU16[(p >> 1) + i] = s.charCodeAt(i);
  return p;
};
const apply = json => text(M._lvc_apply(0, utf16(json), json.length));

// the world map: the glue fetches world.geojson next to the wasm and registers it; a map spec then loads
await M.lvcWorldMap();
const map = '{"chart": "map", "series": [{"type": "heatLand", "lands": [{"name": "square", "value": 1}]}]}';
assert.ok(M._lvc_load(utf16(map), map.length, 0) >= 0, text(M._lvc_text_length()));
assert.deepEqual(errors, []);

// a live engine
assert.equal(M._lvc_clock(0), 0);
assert.equal(M._lvc_panic_length(), -1);
assert.equal(JSON.parse(apply('{"op": "clear", "target": "x"}')).ok, false);

// the panic: the export's error status, the message (with where it happened), one printErr
assert.equal(M._lvc_test_panic(), -1);
const message = text(M._lvc_text_length());
assert.match(message, /^the engine panicked: a test panic \(at .*lib\.rs:\d+:\d+\) \(the engine stopped; reload the page\)$/);
assert.deepEqual(errors, ['lvc-rust-glue: ' + message]);

// the instance is dead: every later call fails the same way, and apply reports it as its JSON result
assert.equal(M._lvc_clock(0), -1);
assert.equal(text(M._lvc_text_length()), message);
assert.equal(M._lvc_load(0, 0, 0), -1);
assert.equal(M._lvc_pending(), 0);
assert.deepEqual(JSON.parse(apply('{"op": "clear", "target": "x"}')), { ok: false, error: message });
assert.equal(errors.length, 1);
console.log('the glue turns a wasm panic into an error status: ok');
