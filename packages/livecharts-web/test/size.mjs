// The package's size budgets (test/size-budgets.json): the wasm engine, the JS (glue, scheduler, view, text
// backend and painter: everything a page loads besides the wasm), and the world map asset, each raw and brotli
// (quality 11, window 24, as the conformance report measures the wasm). Fails when any is over its budget.
//
//   npm run build && node test/size.mjs [--out sizes.json]
import { readFileSync, readdirSync, writeFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { brotliCompressSync, constants } from 'node:zlib';
import path from 'node:path';

const pkg = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const budgets = JSON.parse(readFileSync(path.join(pkg, 'test/size-budgets.json'), 'utf8'));
const brotli = b => brotliCompressSync(b, {
  params: { [constants.BROTLI_PARAM_QUALITY]: 11, [constants.BROTLI_PARAM_LGWIN]: 24, [constants.BROTLI_PARAM_SIZE_HINT]: b.length },
}).length;
const src = path.join(pkg, 'src');
const js = Buffer.concat(readdirSync(src).filter(f => f.endsWith('.js')).sort().map(f => readFileSync(path.join(src, f))));
const assets = {
  wasm: readFileSync(path.join(pkg, 'dist/livecharts.wasm')),
  js,
  worldMap: readFileSync(path.join(pkg, 'dist/world.geojson')),
};
const kb = n => (n / 1000).toFixed(1) + ' KB'; // KB of 1,000 bytes, as the pull requests report the wasm
const sizes = {};
let over = 0;
console.log(`${'asset'.padEnd(10)} ${'raw'.padStart(10)} ${'budget'.padStart(10)} ${'brotli'.padStart(10)} ${'budget'.padStart(10)}`);
for (const [name, bytes] of Object.entries(assets)) {
  const s = { raw: bytes.length, brotli: brotli(bytes) };
  sizes[name] = s;
  const b = budgets[name];
  const flag = k => (s[k] > b[k] ? (over++, ' OVER') : '');
  console.log(`${name.padEnd(10)} ${kb(s.raw).padStart(10)} ${kb(b.raw).padStart(10)} ${kb(s.brotli).padStart(10)} ${kb(b.brotli).padStart(10)}` +
    `${flag('raw')}${flag('brotli')}`);
}
const total = Object.values(sizes).reduce((a, s) => a + s.brotli, 0);
console.log(`a page with a map loads ${kb(total)} brotli (${kb(total - sizes.worldMap.brotli)} without one)`);
const i = process.argv.indexOf('--out');
if (i >= 0) writeFileSync(process.argv[i + 1], JSON.stringify({ sizes, budgets }, null, 1) + '\n');
if (over) {
  console.error(`${over} size over its budget (test/size-budgets.json): raise a budget only with the reason in the pull request`);
  process.exit(1);
}
