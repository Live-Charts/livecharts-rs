// Puts the package's binary assets in dist/: the engine (the wasm build of crates/livecharts-wasm) and the world
// map (LiveCharts' built-in GeoJSON, a separate asset that the engine fetches when a map chart first needs it).
//
//   cargo build --release --target wasm32-unknown-unknown -p livecharts-wasm
//   node scripts/build.mjs [--wasm <file>] [--world <file>]
import { copyFileSync, mkdirSync, statSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import path from 'node:path';

const here = path.dirname(fileURLToPath(import.meta.url));
const root = path.resolve(here, '../../..');
const arg = (name, fallback) => {
  const i = process.argv.indexOf(name);
  return i >= 0 ? path.resolve(process.argv[i + 1]) : fallback;
};
const wasm = arg('--wasm', path.join(root, 'target/wasm32-unknown-unknown/release/livecharts_wasm.wasm'));
const world = arg('--world', path.join(root, 'external/LiveCharts2/src/LiveChartsCore/Geo/world.geojson'));
const dist = path.resolve(here, '../dist');
mkdirSync(dist, { recursive: true });
for (const [from, to] of [[wasm, 'livecharts.wasm'], [world, 'world.geojson']]) {
  copyFileSync(from, path.join(dist, to));
  console.log(`dist/${to}: ${statSync(from).size} bytes (${path.relative(root, from)})`);
}
