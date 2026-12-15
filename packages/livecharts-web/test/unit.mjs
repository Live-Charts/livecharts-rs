// The package's JS API in Node, on the wasm build with the test exports (features conformance and panic-test):
// load, apply, events and their subscriptions, setClock, pointer input, the update throttle, the zoom's 300 ms fit,
// the world map fetched lazily, and a panic: the dead instance, the error event, and a restart.
//
//   cargo build --release --target wasm32-unknown-unknown -p livecharts-wasm --features conformance,panic-test --target-dir target/wasm-test
//   node packages/livecharts-web/test/unit.mjs target/wasm-test/wasm32-unknown-unknown/release/livecharts_wasm.wasm
import { readFileSync } from 'node:fs';
import assert from 'node:assert/strict';
import { createEngine, LiveChartsError } from '../src/index.js';

const wasm = readFileSync(process.argv[2] ?? 'target/wasm-test/wasm32-unknown-unknown/release/livecharts_wasm.wasm');
const text = {
  defaultFamily: () => 'sans-serif',
  metrics: () => [1577, 471, 0, 1469, 1071],
  shape: (family, weight, slant, s) => Array.from(s, () => 285),
  hasFamily: () => false,
};
const world = JSON.stringify({ type: 'FeatureCollection', features: [{ type: 'Feature', properties: { name: 'square' },
  geometry: { type: 'Polygon', coordinates: [[[0, 0], [10, 0], [10, 10], [0, 10], [0, 0]]] } }] });
let worldFetches = 0;
const sleep = ms => new Promise(r => setTimeout(r, ms));
const until = async (what, f, ms = 2000) => {
  const end = Date.now() + ms;
  while (!f()) {
    if (Date.now() > end) throw new Error('timed out waiting for ' + what);
    await sleep(10);
  }
};
let passed = 0;
const test = async (name, f) => {
  await f();
  passed++;
  console.log('ok - ' + name);
};

const engine = await createEngine({
  wasm,
  text,
  worldMap: async () => {
    worldFetches++;
    return world;
  },
});
const LINE = { series: [{ type: 'line', id: 's', values: [3, 1, 4, 1, 5] }] };

await test('a load, a resize and the throttled measure (50 ms, on the animation-frame loop)', async () => {
  const doc = await engine.load(LINE);
  assert.equal(doc.charts.length, 1);
  const chart = doc.charts[0];
  assert.equal(chart.id, 'chart0');
  chart.resize(600, 400);
  assert.equal(chart.pending, true);
  const t0 = Date.now();
  await until('the throttled update', () => chart.stats.count > 0);
  assert.ok(Date.now() - t0 >= 40, 'measured after the throttle');
  assert.equal(chart.pending, false);
  const f = chart.frame();
  assert.ok(f instanceof Float32Array && f.length > 100);
  assert.equal(f[0], 1); // Begin
  assert.equal(f[1], 2); // buffer v2
  doc.remove();
});

await test('apply: a result, or an error that does not throw', async () => {
  const doc = await engine.load(LINE, { animations: false });
  assert.deepEqual(doc.apply({ op: 'append', target: 's', values: [9] }), { ok: true, result: null });
  const bad = doc.apply({ op: 'append', target: 'nothing', values: [1] });
  assert.equal(bad.ok, false);
  assert.match(bad.error, /nothing/);
  doc.remove();
  assert.equal(doc.apply([]).ok, false);
  assert.throws(() => doc.charts[0].measure(), LiveChartsError);
});

await test('events: drained after each call into the subscribers; polled while there are none', async () => {
  const doc = await engine.load({ ...LINE, on: { pointerDown: [{ op: 'append', target: 's', values: [7] }] } });
  const chart = doc.charts[0];
  chart.resize(600, 400);
  chart.measure();
  const seen = [];
  chart.pointer('down', 300, 200);
  chart.pointer('up', 300, 200);
  const polled = doc.events().map(e => e.event);
  assert.ok(polled.includes('pointerDown'), polled.join());
  const off = doc.on('*', e => seen.push(e.event));
  const downs = [];
  doc.on('pointerDown', e => downs.push(e));
  chart.pointer('down', 310, 200);
  assert.ok(seen.includes('pointerDown'), seen.join());
  assert.equal(downs.length, 1);
  assert.equal(downs[0].chart, 'chart0');
  off();
  const before = seen.length;
  chart.pointer('up', 310, 200);
  assert.equal(seen.length, before);
  // a handler may call the engine: the call that raised the event has returned
  doc.on('pointerDown', () => doc.apply({ op: 'append', target: 's', values: [1] }));
  chart.pointer('down', 320, 200);
  doc.remove();
});

await test('setClock freezes the animation clock for every chart', async () => {
  engine.setClock(0);
  const doc = await engine.load(LINE);
  const chart = doc.charts[0];
  chart.resize(600, 400);
  chart.measure();
  const same = (x, y) => x.length === y.length && x.every((v, i) => Object.is(v, y[i]));
  const a = chart.frame();
  engine.setClock(100);
  const b = chart.frame();
  const c = chart.frame(); // still animating, at the same time: the same picture
  assert.ok(!same(a, b), 'the animation moved between 0 and 100 ms');
  assert.ok(c === null || same(b, c), 'the clock is frozen at 100 ms');
  engine.setClock(5000);
  chart.frame();
  assert.equal(chart.frame(), null, 'the animation ended: nothing changes');
  engine.setClock(null);
  doc.remove();
});

await test("the zoom's fit runs 300 ms after the last wheel", async () => {
  const doc = await engine.load({ zoomMode: 'x', series: [{ type: 'line', values: [1, 5, 2, 8, 3, 9, 4] }] });
  const chart = doc.charts[0];
  chart.resize(600, 400);
  chart.measure();
  chart.pointer('wheel', 300, 200, 100); // zoom out past the data: the fit brings it back
  assert.equal(chart.zoomFitPending, true);
  await sleep(150);
  chart.pointer('wheel', 300, 200, 100); // restarts the timer
  await sleep(200);
  assert.equal(chart.zoomFitPending, true, 'still waiting: 300 ms after the last wheel');
  await until('the fit', () => !chart.zoomFitPending, 1000);
  doc.remove();
});

await test('the world map is fetched once, when a map chart first needs it', async () => {
  assert.equal(worldFetches, 0);
  const map = { chart: 'map', series: [{ type: 'heatLand', lands: [{ name: 'square', value: 1 }] }] };
  assert.throws(() => engine.loadSync(map), /world map is not registered/);
  const doc = await engine.load(map);
  const again = await engine.load(map);
  assert.equal(worldFetches, 1);
  doc.charts[0].resize(400, 300);
  doc.charts[0].measure();
  assert.ok(doc.charts[0].frame().length > 0);
  doc.remove();
  again.remove();
});

await test('a panic: the error event, a dead instance, and a restart', async () => {
  const doc = await engine.load(LINE);
  const errors = [];
  engine.on('error', e => errors.push(e));
  assert.throws(() => engine.runtime.call('lvc_test_panic'), e => e instanceof LiveChartsError && e.dead);
  assert.equal(errors.length, 1);
  assert.match(errors[0].message, /^the engine panicked: a test panic \(at .*lib\.rs:\d+:\d+\) \(the engine stopped/);
  assert.equal(engine.dead, errors[0].message);
  // every later call fails the same way without entering the instance; apply reports it as its result
  assert.throws(() => doc.charts[0].measure(), e => e.dead && e.message === engine.dead);
  assert.deepEqual(doc.apply({ op: 'clear', target: 's' }), { ok: false, error: engine.dead });
  await assert.rejects(engine.load(LINE), e => e.dead);
  assert.equal(errors.length, 1);
  // a new instance: the maps registered before are registered again; the old documents are gone
  await engine.restart();
  assert.equal(engine.dead, null);
  assert.throws(() => doc.charts[0].measure(), /restarted/);
  const map = await engine.load({ chart: 'map', series: [{ type: 'heatLand', lands: [{ name: 'square', value: 1 }] }] });
  assert.equal(worldFetches, 1);
  const line = await engine.load(LINE);
  line.charts[0].resize(300, 200);
  line.charts[0].measure();
  assert.ok(line.charts[0].frame().length > 0);
  map.remove();
  line.remove();
});

console.log(`${passed} tests passed`);
process.exit(0);
