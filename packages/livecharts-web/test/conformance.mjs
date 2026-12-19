// The conformance corpus through the wasm build and this package: every spec and suite of the references, driven
// as the native runner drives them (crates/conformance/src/drive.rs: the same engine calls in the same order), each
// frame compared with the oracle's float for float (bit patterns). The text host is the oracle's recorded table
// (references/text.json), as for the native runner. Also checks the tight-bounds table (conformance/tightbounds.tsv)
// through the wasm build.
//
// Needs the engine built with the conformance driver's exports (feature conformance):
//   cargo build --release --target wasm32-unknown-unknown -p livecharts-wasm --features conformance --target-dir target/conformance
//   node packages/livecharts-web/test/conformance.mjs --wasm target/conformance/wasm32-unknown-unknown/release/livecharts_wasm.wasm \
//     --references artifacts/references [--corpus corpus] [--world <world.geojson>] [--tight-bounds conformance/tightbounds.tsv] \
//     [--tight-bounds-wasm packages/livecharts-web/test/tightbounds-wasm.tsv] [--out results.json] [spec ...]
// Exits 1 when any suite differs, or a table row differs other than as tightbounds-wasm.tsv lists it.
//
// The C# wasm build (hosts/dotnet-wasm, LiveCharts itself with NativeAOT-LLVM; published with -p:LvcConformance=true)
// has the same exports and runs through the same driver:
//   node packages/livecharts-web/test/conformance.mjs --engine dotnet --wasm <out>/LiveChartsWasm.wasm \
//     --glue <out>/LiveChartsWasm.js --references artifacts/references

import { readFileSync, readdirSync, existsSync, writeFileSync } from 'node:fs';
import path from 'node:path';
import { createEngine, LiveChartsError } from '../src/engine.js';
import { compile } from '../src/runtime.js';
import { dotnetRuntime } from './dotnet-runtime.mjs';

const argv = process.argv.slice(2);
const opt = (name, fallback) => {
  const i = argv.indexOf(name);
  return i >= 0 ? argv[i + 1] : fallback;
};
const positional = argv.filter((a, i) => !a.startsWith('--') && !(i > 0 && argv[i - 1].startsWith('--')));
const wasmPath = opt('--wasm', 'target/conformance/wasm32-unknown-unknown/release/livecharts_wasm.wasm');
const refsDir = opt('--references', 'artifacts/references');
const corpus = opt('--corpus', 'corpus');
const worldPath = opt('--world', 'external/LiveCharts2/src/LiveChartsCore/Geo/world.geojson');
const boundsPath = opt('--tight-bounds', null);
// the rows the wasm build measures differently (test/tightbounds-wasm.tsv): each must give exactly what it lists
const boundsExpectedPath = opt('--tight-bounds-wasm', new URL('./tightbounds-wasm.tsv', import.meta.url).pathname);
const outPath = opt('--out', null);
// 'rust' (crates/livecharts-wasm) or 'dotnet' (hosts/dotnet-wasm, started through its Emscripten glue, --glue)
const engineKind = opt('--engine', 'rust');
const gluePath = opt('--glue', null);
if (engineKind !== 'rust' && engineKind !== 'dotnet') throw new Error(`--engine: rust or dotnet, not ${engineKind}`);
if (engineKind === 'dotnet' && !gluePath) throw new Error('--engine dotnet needs --glue <LiveChartsWasm.js>');

const WIDTH = 900;
const HEIGHT = 600;
const ZOOM_FIT_DELAY = 300;
const FOLDERS = ['samples', 'dynamic', 'animation', 'perf'];
const SUITES = ['settled', 'hover', 'anim', 'steps'];

// ------------------------------------------------------------------ the oracle's text table as the text host

function tableHost(file) {
  const t = JSON.parse(readFileSync(file, 'utf8'));
  let misses = [];
  const miss = q => {
    if (misses.length < 20) misses.push(q);
  };
  return {
    defaultFamily: () => t.defaultFamily ?? '',
    metrics(family, weight, slant) {
      const k = `${family}|${weight}|${slant}`;
      const m = t.metrics[k];
      if (m) return m;
      miss(`metrics ${k}`);
      return [0, 0, 0, 0, 0];
    },
    shape(family, weight, slant, text) {
      const k = `${family}|${weight}|${slant}|${text}`;
      const a = t.shape[k];
      if (a) return a;
      miss(`shape ${JSON.stringify(k)}`);
      return new Array(text.length).fill(0);
    },
    hasFamily(family) {
      const b = t.families[family];
      if (b !== undefined) return b === true;
      miss(`family ${JSON.stringify(family)}`);
      return false;
    },
    miss,
    takeMisses() {
      const m = misses;
      misses = [];
      return m;
    },
  };
}

// ------------------------------------------------------------------ references

function list(dir) {
  const names = [];
  for (const folder of FOLDERS) {
    const d = path.join(dir, folder);
    if (!existsSync(d)) continue;
    for (const f of readdirSync(d)) if (f.endsWith('.json')) names.push(`${folder}/${f.slice(0, -5)}`);
  }
  return names.sort((a, b) => (a < b ? -1 : a > b ? 1 : 0));
}

/** The .frames format: per frame a .NET BinaryWriter string (7-bit length + UTF-8), an i32 count, count f32. */
function readFrames(b) {
  const out = new Map();
  let i = 0;
  const dv = new DataView(b.buffer, b.byteOffset, b.byteLength);
  while (i < b.length) {
    let len = 0;
    let shift = 0;
    for (;;) {
      const c = b[i++];
      len |= (c & 0x7f) << shift;
      shift += 7;
      if (!(c & 0x80)) break;
    }
    const key = Buffer.from(b.buffer, b.byteOffset + i, len).toString('utf8');
    i += len;
    const n = dv.getInt32(i, true);
    i += 4;
    const f = new Float32Array(n);
    for (let k = 0; k < n; k++) f[k] = dv.getFloat32(i + 4 * k, true);
    i += 4 * n;
    out.set(key, f);
  }
  return out;
}

function loadReference(name) {
  const doc = JSON.parse(readFileSync(path.join(refsDir, `${name}.json`), 'utf8'));
  const frames = readFrames(readFileSync(path.join(refsDir, `${name}.frames`)));
  return {
    name,
    doc,
    frames,
    suite: s => doc.suites?.[s] ?? {},
    has: s => doc.suites?.[s] !== undefined,
    keys: s => (doc.suites?.[s]?.frames ?? []).map(f => f.key).filter(k => typeof k === 'string'),
    error: s => (typeof doc.suites?.[s]?.error === 'string' ? doc.suites[s].error : null),
  };
}

/** The corpus spec as the engines load it: without its test-only "test" blocks (key order kept). */
function specJson(name) {
  const root = JSON.parse(readFileSync(path.join(corpus, `${name}.json`), 'utf8'));
  delete root.test;
  if (Array.isArray(root.charts)) for (const c of root.charts) if (c && typeof c === 'object') delete c.test;
  return JSON.stringify(root);
}

// ------------------------------------------------------------------ the driver (drive.rs)

class NotPorted extends Error {}

/** An engine error, as the native runner classifies it: "not ported yet: ..." or any other failure. */
const classify = e => {
  if (e instanceof LiveChartsError && e.message.startsWith('not ported yet: ')) return new NotPorted(e.message.slice(16));
  return e;
};

const point = v => (Array.isArray(v) && v.length >= 2 && typeof v[0] === 'number' ? [v[0], v[1]] : null);

function makeDriver(engine) {
  const r = () => engine.runtime;
  const hover = (chart, p) => r().check('lvc_test_hover', chart.handle, p[0], p[1]);
  const pointerEvent = (chart, kind, p, pressed) =>
    r().check('lvc_test_pointer_event', chart.handle, { move: 0, down: 1, up: 2 }[kind], p[0], p[1], pressed ? 1 : 0);
  // lvc_frame measures a forced update itself (a globe rotating), where the native runner's anim suite calls forced()
  const frame = chart => chart.frame() ?? new Float32Array(0);

  function open(json, animations) {
    const doc = engine.loadSync(json, { animations });
    for (const c of doc.charts) c.resize(WIDTH, HEIGHT);
    for (const c of doc.charts) c.measure();
    return doc;
  }

  function settled(ref, suite, json, out) {
    engine.setClock(0);
    const doc = open(json, false);
    const p = suite === 'hover' ? [WIDTH / 2, HEIGHT / 2] : point(ref.doc.settledPointer);
    if (p) for (const c of doc.charts) hover(c, p);
    doc.charts.forEach((c, i) => out.push([`${suite}.c${i}`, frame(c)]));
  }

  function applyOps(doc, ops, at, oracleLog) {
    for (const op of ops ?? []) {
      const res = doc.apply(op);
      if (!res.ok) {
        // an operation the oracle also rejected is skipped on both sides
        const prefix = `t=${at} op failed`;
        if (!oracleLog.some(l => l.startsWith(prefix))) throw classify(new LiveChartsError(res.error));
      }
    }
  }

  function animated(ref, json, out) {
    const s = ref.doc.schedule ?? {};
    const [from, to, step] = [s.from ?? 0, s.to ?? 0, s.step ?? 50];
    const events = s.events ?? [];
    const oracleLog = (ref.suite('anim').log ?? []).filter(l => typeof l === 'string');
    engine.setClock(0);
    const doc = open(json, true);
    const charts = doc.charts;
    let next = 0;
    for (let time = from; time <= to; time += step) {
      while (next < events.length && (events[next].at ?? 0) <= time) {
        const e = events[next++];
        const at = e.at ?? 0;
        engine.setClock(at);
        applyOps(doc, e.ops, at, oracleLog);
        const click = point(e.click);
        if (click) {
          hover(charts[0], click);
          pointerEvent(charts[0], 'move', click, false);
          pointerEvent(charts[0], 'down', click, true);
          pointerEvent(charts[0], 'up', click, false);
        }
        for (const c of charts) c.measure();
        const move = point(e.move);
        if (move) for (const c of charts) hover(c, move);
        if (click) hover(charts[0], click);
      }
      engine.setClock(time);
      charts.forEach((c, i) => out.push([`anim.c${i}.t${time}`, frame(c)]));
    }
  }

  function stepped(ref, json, out) {
    const s = ref.doc.steps ?? {};
    const [from, to, step] = [s.from ?? 0, s.to ?? 0, s.step ?? 50];
    const events = s.events ?? [];
    const oracleLog = (ref.suite('steps').log ?? []).filter(l => typeof l === 'string');
    engine.setClock(0);
    const doc = open(json, true);
    const charts = doc.charts;
    const fits = charts.map(() => null);
    let next = 0;
    for (let time = from; time <= to; time += step) {
      for (let i = 0; i < charts.length; i++) {
        const due = fits[i];
        if (due === null || due > time) continue;
        fits[i] = null;
        engine.setClock(due);
        const calls = charts.map((c) => r().check('lvc_test_update_requests', c.handle));
        charts[i].zoomFit();
        // the updates the fit requested, in chart order, as the oracle counts the update throttler's calls: an
        // update still pending from an earlier measure (a shared axis' range) is not the fit's
        charts.forEach((c, k) => {
          if (r().check('lvc_test_update_requests', c.handle) !== calls[k]) c.measure();
        });
        doc.events();
      }
      while (next < events.length && (events[next].at ?? 0) <= time) {
        const e = events[next++];
        const at = e.at ?? 0;
        engine.setClock(at);
        const target = e.chart ?? 0;
        const chart = charts[target];
        if (!chart) throw new Error(`no chart ${target}`);
        for (const g of e.pointer ?? []) {
          const kind = g[0] === 'drag' ? 'move' : g[0];
          chart.pointer(kind, g[1] ?? 0, g[2] ?? 0, g[3] ?? 0);
        }
        if (chart.zoomFitPending) fits[target] = at + ZOOM_FIT_DELAY;
        applyOps(doc, e.ops, at, oracleLog);
        if (e.reattach === true) {
          for (const c of charts) {
            c.detach();
            c.attach();
          }
        }
        for (const c of charts) c.measure();
        doc.events(); // a host drains them
      }
      engine.setClock(time);
      charts.forEach((c, i) => out.push([`steps.c${i}.t${time}`, frame(c)]));
    }
  }

  return { settled, animated, stepped };
}

// ------------------------------------------------------------------ comparison

const bits = f => new Uint32Array(f.buffer, f.byteOffset, f.length);

/** The distance in units in the last place between two floats (their order in the integers). */
function ulps(a, b) {
  const ord = u => (u & 0x80000000 ? -(u & 0x7fffffff) : u);
  return Math.abs(ord(a) - ord(b));
}

/** The first difference between two buffers, and how many floats differ (bit patterns). */
function diff(theirs, mine) {
  const n = Math.min(theirs.length, mine.length);
  const [a, b] = [bits(theirs), bits(mine)];
  let first = null;
  let count = 0;
  let maxUlps = 0;
  for (let i = 0; i < n; i++) {
    if (a[i] !== b[i]) {
      count++;
      maxUlps = Math.max(maxUlps, ulps(a[i], b[i]));
      first ??= `float ${i} of ${theirs.length}: ${theirs[i]} expected, ${mine[i]} found`;
    }
  }
  if (theirs.length !== mine.length) {
    const why = theirs.length === 0
      ? `the oracle's chart did not change (no frame), the wasm engine recorded ${mine.length} floats`
      : mine.length === 0
        ? `the wasm engine recorded no frame (unchanged), the oracle recorded ${theirs.length} floats`
        : `${theirs.length} floats expected, ${mine.length} found`;
    return { first: first ?? why, count: count + Math.abs(theirs.length - mine.length), maxUlps: Infinity };
  }
  return first === null ? null : { first, count, maxUlps };
}

function compare(ref, suite, frames) {
  const keys = ref.keys(suite);
  if (keys.length !== frames.length)
    return { outcome: 'FAIL', frames: keys.length, passed: 0, detail: `${frames.length} frames, the reference has ${keys.length}` };
  let passed = 0;
  let first = null;
  const differing = [];
  keys.forEach((key, i) => {
    const [rkey, mine] = frames[i];
    const theirs = ref.frames.get(key);
    if (!theirs) {
      first ??= `${key}: missing in the .frames file`;
      return;
    }
    if (key !== rkey) {
      first ??= `frame ${rkey}, the reference has ${key}`;
      return;
    }
    const d = diff(theirs, mine);
    if (d === null) passed++;
    else {
      first ??= `${key}: ${d.first}`;
      differing.push({ frame: key, floats: d.count, maxUlps: d.maxUlps });
    }
  });
  return first === null
    ? { outcome: 'pass', frames: keys.length, passed, detail: '' }
    : { outcome: 'FAIL', frames: keys.length, passed, detail: first, differing };
}

// ------------------------------------------------------------------ the tight-bounds table

function unescape(s) {
  return s.replace(/\\(.)/g, (_, c) => ({ t: '\t', n: '\n', r: '\r' })[c] ?? c);
}

function tightBounds(engine, file, expectedFile) {
  const r = engine.runtime;
  const known = new Map(); // path -> the wasm result that tightbounds-wasm.tsv lists
  if (expectedFile && existsSync(expectedFile))
    for (const line of readFileSync(expectedFile, 'utf8').split('\n')) {
      if (!line || line.startsWith('#')) continue;
      const c = line.split('\t');
      known.set(c[0], `${c[1]}\t${c[2]}`);
    }
  const summary = { rows: 0, matched: 0, invalid: 0, failures: [], known: [], unexpected: [] };
  for (const line of readFileSync(file, 'utf8').split('\n')) {
    if (!line || line.startsWith('#')) continue;
    const cols = line.split('\t');
    const expected = cols[1] === 'invalid' ? 'invalid' : `${cols[1]}\t${cols[2]}`;
    summary.rows++;
    if (expected === 'invalid') summary.invalid++;
    const svg = unescape(cols[0]);
    const status = r.withString(svg, (p, n) => r.call('lvc_test_tight_bounds', p, n));
    let got;
    let found = null;
    if (status === -2) got = 'invalid';
    else if (status < 0) got = 'error: ' + r.lastText();
    else {
      found = bits(r.floats(4).slice());
      got = `${status === 1}\t${Array.from(found, x => x.toString(16).padStart(8, '0')).join(' ')}`;
    }
    const listed = known.get(cols[0]);
    if (got === expected) {
      summary.matched++;
      if (listed !== undefined) summary.unexpected.push({ path: cols[0], why: 'listed in tightbounds-wasm.tsv, but it matches the table now' });
    } else {
      let maxUlps = null;
      if (found && cols[2]) {
        const want = cols[2].split(' ').map(h => parseInt(h, 16) >>> 0);
        maxUlps = Math.max(...want.map((w, k) => ulps(w, found[k])));
      }
      const f = { path: cols[0], expected, got, maxUlps };
      summary.failures.push(f);
      if (listed === got) summary.known.push(f);
      else summary.unexpected.push({ ...f, why: listed === undefined ? 'differs from the table' : `differs from tightbounds-wasm.tsv (${listed})` });
    }
  }
  return summary;
}

// ------------------------------------------------------------------ main

const table = tableHost(path.join(refsDir, 'text.json'));
const engine = await createEngine({
  wasm: await compile(readFileSync(wasmPath)),
  text: table,
  scheduler: 'manual',
  worldMap: null,
  // the driver always controls the clock: a read of the wall clock (now()) fails the suite, as natively
  clock: { now: () => 0, localNow: () => (table.miss('now(): the wall clock'), 0) },
  runtime: engineKind === 'dotnet' ? dotnetRuntime(gluePath) : undefined,
});
engine.registerMap('world', readFileSync(worldPath, 'utf8'));
for (const dir of readdirSync(corpus, { withFileTypes: true })) {
  const assets = path.join(corpus, dir.name, 'assets');
  if (!dir.isDirectory() || !existsSync(assets)) continue;
  for (const f of readdirSync(assets))
    if (f.endsWith('.geojson')) engine.registerMap(`assets/${f}`, readFileSync(path.join(assets, f), 'utf8'));
}

const driver = makeDriver(engine);
const names = positional.length ? positional : list(refsDir);
const results = {};
const counts = { pass: 0, FAIL: 0, 'not ported yet': 0, 'oracle error': 0 };
const failures = [];
const started = performance.now();
console.log(`${'spec'.padEnd(48)} ${SUITES.map(s => s.padEnd(22)).join(' ')}`);
for (const name of names) {
  const ref = loadReference(name);
  const json = specJson(name);
  const suites = {};
  const cells = [];
  for (const suite of SUITES) {
    if (!ref.has(suite)) {
      cells.push('-');
      continue;
    }
    let o;
    const oracleError = ref.error(suite);
    if (oracleError) o = { outcome: 'oracle error', frames: ref.keys(suite).length, passed: 0, detail: oracleError };
    else {
      engine.runtime.check('lvc_test_reset');
      table.takeMisses();
      const frames = [];
      let error = null;
      try {
        if (suite === 'anim') driver.animated(ref, json, frames);
        else if (suite === 'steps') driver.stepped(ref, json, frames);
        else driver.settled(ref, suite, json, frames);
      } catch (e) {
        error = classify(e);
        if (!(error instanceof NotPorted) && !(error instanceof LiveChartsError)) throw e;
      }
      engine.setClock(-1);
      const misses = table.takeMisses();
      if (error instanceof NotPorted) o = { outcome: 'not ported yet', frames: ref.keys(suite).length, passed: 0, detail: error.message };
      else if (error) o = { outcome: 'FAIL', frames: 0, passed: 0, detail: error.message };
      else if (misses.length) o = { outcome: 'FAIL', frames: frames.length, passed: 0, detail: `text question not in the oracle's table: ${misses[0]}` };
      else o = compare(ref, suite, frames);
    }
    counts[o.outcome]++;
    if (o.outcome === 'FAIL') failures.push({ spec: name, suite, ...o });
    suites[suite] = o;
    cells.push(o.outcome === 'pass' || o.outcome === 'FAIL' ? `${o.outcome} ${o.passed}/${o.frames}` : o.outcome);
  }
  console.log(`${name.padEnd(48)} ${cells.map(c => c.padEnd(22)).join(' ')}`);
  results[name] = suites;
}
const total = Object.values(counts).reduce((a, b) => a + b, 0);
const seconds = ((performance.now() - started) / 1000).toFixed(1);
console.log(`\n${names.length} specs, ${total} suites through the ${engineKind === 'dotnet' ? 'C# wasm build' : 'wasm build'} and livecharts-web: ${counts.pass} pass (bit-exact), ` +
  `${counts.FAIL} fail, ${counts['not ported yet']} not ported yet, ${counts['oracle error']} skipped by the oracle (${seconds} s)`);
for (const f of failures) {
  console.log(`FAIL ${f.spec} ${f.suite}: ${f.detail}`);
  for (const d of f.differing ?? []) console.log(`  ${d.frame}: ${d.floats} floats differ, at most ${d.maxUlps} ulp`);
}

let bounds = null;
if (boundsPath) {
  bounds = tightBounds(engine, boundsPath, boundsExpectedPath);
  console.log(`\ntight-bounds table (${boundsPath}) through the wasm build: ${bounds.matched} of ${bounds.rows} paths match ` +
    `(${bounds.invalid} invalid paths); ${bounds.known.length} differ as tightbounds-wasm.tsv lists (the platform's ` +
    `sin, cos, tan and atan2: ${bounds.known.map(f => f.maxUlps).sort((a, b) => a - b).join(', ')} ulp), ` +
    `${bounds.unexpected.length} unexpected`);
  for (const f of bounds.unexpected)
    console.log(`  DIFF ${f.path}: ${f.why}${f.got ? `: expected ${f.expected}, got ${f.got}` : ''}${f.maxUlps != null ? ` (${f.maxUlps} ulp)` : ''}`);
}

if (outPath) {
  writeFileSync(outPath, JSON.stringify({ engine: engineKind === 'dotnet' ? 'dotnet-wasm' : 'livecharts-wasm', counts, specs: results, tightBounds: bounds }, null, 1) + '\n');
}
const failed = counts.FAIL + counts['not ported yet'] + (bounds ? bounds.unexpected.length : 0);
process.exit(failed > 0 ? 1 : 0);
