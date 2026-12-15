// The browser's text backend: the engine's text host (crates/livecharts-core/src/host.rs, `Host`) answered with the
// page's fonts through CanvasRenderingContext2D.measureText. The engine lays labels out with these measurements, so
// the painter draws every text run with the same CSS font string (cssFont), and the two agree.
//
// Ported from the LiveCharts JSON spike's browser engine (its lvcText object), where it was checked against Skia.

const GENERIC = new Set(['serif', 'sans-serif', 'monospace', 'cursive', 'fantasy', 'system-ui', 'ui-serif',
  'ui-sans-serif', 'ui-monospace', 'ui-rounded', 'math', 'emoji', 'fangsong']);

/** A family name as CSS: generic families bare, the others quoted. */
export const cssFamily = family => (GENERIC.has(family) ? family : `"${family.replace(/["\\]/g, '\\$&')}"`);

/**
 * The CSS font the engine measures text with, and the painter draws it with. slant: 0 upright, 1 italic,
 * 2 oblique (SKFontStyleSlant).
 */
export const cssFont = (family, weight, slant, size) =>
  `${slant === 1 ? 'italic ' : slant === 2 ? 'oblique ' : ''}${weight} ${size}px ${cssFamily(family)}, sans-serif`;

/** The size metrics are measured at: Chromium rounds ascent and descent to whole pixels, exact at 2048. */
const METRICS_SIZE = 2048;
/** The size advances are measured at: SKShaper's HarfBuzz scale. */
const SHAPE_SIZE = 512;

/**
 * The text host of a browser page (or a worker with OffscreenCanvas).
 *
 * options.defaultFamily: SKTypeface.Default's stand-in; by default the platform's usual UI family that the page
 * has (Helvetica on Apple platforms, Segoe UI on Windows, Roboto on Android, Noto Sans or DejaVu Sans on Linux).
 */
export function browserText(options = {}) {
  const canvas = typeof OffscreenCanvas !== 'undefined'
    ? new OffscreenCanvas(1, 1)
    : globalThis.document?.createElement('canvas');
  if (!canvas) throw new Error('browserText: no canvas (OffscreenCanvas or a document) to measure text with');
  const ctx = canvas.getContext('2d');
  const ua = globalThis.navigator?.userAgent ?? '';
  const isApple = /Mac|iPhone|iPad/.test(ua) && !/Firefox\//.test(ua);
  let font = '';
  const setFont = css => {
    if (css !== font) {
      ctx.font = css;
      font = css;
    }
  };

  const families = new Map();
  const metricsCache = new Map();
  const widths = new Map(); // css font -> Map(string -> width at SHAPE_SIZE)
  let defaultFamily = null;

  /** Whether the page can draw a family: a test string measures differently than with a generic fallback alone. */
  function hasFamily(family) {
    if (GENERIC.has(family)) return true;
    let has = families.get(family);
    if (has !== undefined) return has;
    has = false;
    const probe = 'mmmmmmmmmmlli1WQ@#.,';
    for (const base of ['monospace', 'serif', 'sans-serif']) {
      setFont(`72px ${base}`);
      const w0 = ctx.measureText(probe).width;
      setFont(`72px ${cssFamily(family)}, ${base}`);
      if (ctx.measureText(probe).width !== w0) {
        has = true;
        break;
      }
    }
    families.set(family, has);
    return has;
  }

  function pickDefault() {
    if (options.defaultFamily) return options.defaultFamily;
    const candidates = /Mac|iPhone|iPad/.test(ua) ? ['Helvetica', 'Helvetica Neue', 'Arial']
      : /Windows/.test(ua) ? ['Segoe UI', 'Arial']
        : /Android/.test(ua) ? ['Roboto', 'Noto Sans']
          : ['Noto Sans', 'DejaVu Sans', 'Liberation Sans', 'Arial', 'Roboto'];
    return candidates.find(hasFamily) ?? 'sans-serif';
  }

  // Chromium and WebKit on Apple platforms add 15% of the line height to the ascent of Times, Helvetica and Courier
  // (to match their Windows counterparts); Skia reports the font's own ascent, so the adjustment is taken out:
  // ascent' = ascent + floor((ascent + descent) * 0.15 + 0.5), in whole pixels.
  function undoAppleAscent(family, ascent, descent) {
    if (!isApple || !['times', 'helvetica', 'courier'].includes(family.toLowerCase())) return ascent;
    for (let a = Math.floor((ascent - 0.15 * descent) / 1.15) - 2; a <= ascent; a++)
      if (a + Math.floor((a + descent) * 0.15 + 0.5) === ascent) return a;
    return ascent;
  }

  /** The line gap is not in TextMetrics: a line box of line-height normal is ascent + descent + gap. */
  function lineGap(css, ascent, descent) {
    const doc = globalThis.document;
    if (!doc?.body) return 0;
    const el = doc.createElement('div');
    el.style.cssText = 'position:absolute;left:-99999px;top:0;visibility:hidden;white-space:pre;margin:0;padding:0;border:0';
    el.style.font = css;
    el.style.lineHeight = 'normal';
    el.textContent = 'H';
    doc.body.appendChild(el);
    const h = el.getBoundingClientRect().height;
    el.remove();
    return Math.max(0, Math.round(h - ascent - descent));
  }

  return {
    defaultFamily: () => (defaultFamily ??= pickDefault()),
    hasFamily,
    /** [ascent, descent, leading, capHeight, xHeight] at 2048 px, positive. */
    metrics(family, weight, slant) {
      const css = cssFont(family, weight, slant, METRICS_SIZE);
      let m = metricsCache.get(css);
      if (m) return m;
      setFont(css);
      const H = ctx.measureText('H');
      const x = ctx.measureText('x');
      const gap = lineGap(css, H.fontBoundingBoxAscent, H.fontBoundingBoxDescent);
      const ascent = undoAppleAscent(family, H.fontBoundingBoxAscent, H.fontBoundingBoxDescent);
      m = [ascent, H.fontBoundingBoxDescent, gap, H.actualBoundingBoxAscent, x.actualBoundingBoxAscent];
      metricsCache.set(css, m);
      return m;
    },
    /**
     * One advance per code point at 512 px, rounded as HarfBuzz rounds them: each glyph's advance plus the pair
     * kerning with the next one (width(ab) - width(a) - width(b)).
     */
    shape(family, weight, slant, text) {
      const css = cssFont(family, weight, slant, SHAPE_SIZE);
      setFont(css);
      let w = widths.get(css);
      if (!w) widths.set(css, (w = new Map()));
      const W = s => {
        let v = w.get(s);
        if (v === undefined) w.set(s, (v = ctx.measureText(s).width));
        return v;
      };
      const cps = Array.from(text);
      const out = new Array(cps.length);
      for (let i = 0; i < cps.length; i++) {
        let a = Math.round(W(cps[i]));
        if (i + 1 < cps.length) a += Math.round(W(cps[i] + cps[i + 1]) - W(cps[i]) - W(cps[i + 1]));
        out[i] = a;
      }
      if (w.size > 50000) w.clear();
      return out;
    },
    cssFont,
  };
}
