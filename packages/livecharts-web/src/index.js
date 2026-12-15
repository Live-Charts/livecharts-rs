// livecharts-web: the livecharts-rs engine in the browser (an experiment; see README.md).
//
//   import { createEngine, mount } from 'livecharts-web';
//   const engine = await createEngine();
//   const doc = await engine.load({ series: [{ type: 'line', values: [3, 1, 4] }] });
//   mount(doc.charts[0], document.querySelector('canvas'));

export { createEngine, Engine, Document, Chart, LiveChartsError } from './engine.js';
export { mount, View } from './view.js';
export { browserText, cssFont } from './text.js';
export { paint, Painter } from './painter.js';

import { createEngine } from './engine.js';
import { mount } from './view.js';

let shared = null;

/**
 * The shortest way to show a spec: loads it in a shared engine (started on first use with the default options)
 * and mounts its first chart on the canvas (a layout's charts: pass one canvas per chart). Returns the document.
 */
export async function render(canvas, spec, options = {}) {
  const engine = options.engine ?? (await (shared ??= createEngine()));
  const doc = await engine.load(spec, options);
  const canvases = Array.isArray(canvas) ? canvas : [canvas];
  doc.charts.forEach((c, i) => canvases[i] && mount(c, canvases[i], options));
  return doc;
}
