// The headless-browser smoke test: the package in Chromium (Playwright), on a HiDPI page (deviceScaleFactor 2), with
// the browser's fonts. A cartesian line chart, a column chart, a pie, a polar chart and the world map (its asset
// fetched only when the map loads) are rendered from the corpus; then a hover over the line chart and a wheel zoom
// on a zoomable one. Each picture must be painted (non-empty), at the canvas' device-pixel size, and stable (the
// same pixels once the animations ended). Pixels are not compared with Skia (Canvas 2D anti-aliasing differs); the
// screenshots are written to test-results/smoke/ (CI uploads them).
//
//   npm run build && node test/smoke.mjs        (in packages/livecharts-web; npx playwright install chromium)
import { chromium } from 'playwright';
import { mkdirSync, writeFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import path from 'node:path';
import assert from 'node:assert/strict';
import { serve } from '../scripts/serve.mjs';

const out = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../test-results/smoke');
mkdirSync(out, { recursive: true });
const server = await serve(0);
const base = `http://127.0.0.1:${server.address().port}`;
const browser = await chromium.launch();
const page = await browser.newPage({ deviceScaleFactor: 2, viewport: { width: 1280, height: 900 } });
const problems = [];
page.on('pageerror', e => problems.push('page error: ' + e.message));
page.on('console', m => {
  if (m.type() === 'error' || m.type() === 'warning') problems.push(`console ${m.type()}: ${m.text()}`);
});
const requests = [];
page.on('request', r => requests.push(new URL(r.url()).pathname));

const results = [];
let failed = 0;
const check = async (name, f) => {
  try {
    const r = await f();
    results.push({ name, ok: true, ...r });
    console.log(`ok - ${name}${r?.note ? ` (${r.note})` : ''}`);
  } catch (e) {
    failed++;
    results.push({ name, ok: false, error: e.message });
    console.log(`not ok - ${name}: ${e.message}`);
  }
};

/** Waits until the canvas stops changing (400 ms without a new picture, at most 8 s); returns its last state. */
async function settle(id) {
  let last = await page.evaluate(i => window.smoke.inspect(i), id);
  let since = Date.now();
  const end = Date.now() + 8000;
  while (Date.now() - since < 400) {
    if (Date.now() > end) throw new Error(`${id} never settled`);
    await page.waitForTimeout(50);
    const s = await page.evaluate(i => window.smoke.inspect(i), id);
    if (s.hash !== last.hash) {
      last = s;
      since = Date.now();
    }
  }
  return last;
}

/** The canvas' center in the viewport, scrolled into view first (a screenshot may have scrolled it away). */
async function center(id) {
  const canvas = page.locator('#' + id);
  await canvas.scrollIntoViewIfNeeded();
  const box = await canvas.boundingBox();
  return { x: box.x + box.width / 2, y: box.y + box.height / 2 };
}

async function shot(id, file) {
  await page.locator('#' + id).screenshot({ path: path.join(out, file) });
}

/** A rendered chart: painted, at 2x, stable. */
function painted(s, id) {
  assert.equal(s.width, 1200, `${id}: the canvas has 2 device pixels per CSS pixel`);
  assert.equal(s.height, 800);
  assert.ok(s.painted > 0.01, `${id}: ${(s.painted * 100).toFixed(2)}% of the pixels are painted`);
  assert.ok(s.colors > 8, `${id}: ${s.colors} colors`);
}

await page.goto(`${base}/packages/livecharts-web/test/smoke.html`);
await page.waitForFunction(() => window.smokeReady === true, null, { timeout: 15000 });

const ids = {};
for (const [name, spec] of [
  ['cartesian lines', 'samples/Lines.Basic'],
  ['cartesian columns', 'samples/Bars.Basic'],
  ['pie', 'samples/Pies.Basic'],
  ['polar', 'samples/Polar.Basic'],
  ['zoomable lines', 'samples/Lines.Zoom'],
]) {
  await check(name, async () => {
    const id = (ids[name] = await page.evaluate(n => window.smoke.show(n), spec));
    const s = await settle(id);
    painted(s, id);
    const again = await page.evaluate(i => window.smoke.inspect(i), id);
    await page.waitForTimeout(300);
    assert.equal((await page.evaluate(i => window.smoke.inspect(i), id)).hash, again.hash, `${id} is stable`);
    await shot(id, `${id}.png`);
    return { painted: s.painted, colors: s.colors };
  });
}

await check('the world map, its asset fetched when the map loads', async () => {
  assert.ok(!requests.some(p => p.endsWith('/world.geojson')), 'not fetched before a map needs it');
  const id = await page.evaluate(n => window.smoke.show(n), 'samples/Maps.World');
  const s = await settle(id);
  painted(s, id);
  assert.equal(requests.filter(p => p.endsWith('/world.geojson')).length, 1, 'fetched once');
  await shot(id, `${id}.png`);
  return { painted: s.painted, colors: s.colors };
});

await check('a hover shows the tooltip', async () => {
  const id = ids['cartesian lines'];
  const before = await settle(id);
  const box = await center(id);
  await page.mouse.move(box.x, box.y);
  const after = await settle(id);
  assert.notEqual(after.hash, before.hash, 'the picture changed');
  painted(after, id);
  await shot(id, `${id}_hover.png`);
  await page.mouse.move(0, 0);
  return { note: 'the tooltip and the hovered point changed the picture' };
});

await check('a wheel zooms in', async () => {
  const id = ids['zoomable lines'];
  const before = await settle(id);
  const box = await center(id);
  await page.mouse.move(box.x, box.y);
  await page.mouse.wheel(0, -100);
  await page.mouse.wheel(0, -100);
  await page.mouse.move(0, 0);
  const after = await settle(id);
  assert.notEqual(after.hash, before.hash, 'the picture changed');
  painted(after, id);
  await shot(id, `${id}_zoomed.png`);
  return { note: 'two wheel steps, then the 300 ms fit' };
});

await check('no page errors, console errors or warnings', async () => {
  assert.deepEqual(problems, []);
});

writeFileSync(path.join(out, 'results.json'), JSON.stringify(results, null, 1) + '\n');
await browser.close();
server.close();
console.log(`${results.length - failed} of ${results.length} smoke checks passed; screenshots in ${path.relative(process.cwd(), out)}`);
process.exit(failed ? 1 : 0);
