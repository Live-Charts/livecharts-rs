// The Canvas 2D painter for the command buffer v2 (spec/BUFFER.md), with HiDPI: paint(ctx, frame, dpr) draws a frame
// recorded in CSS pixels on a canvas of dpr device pixels per CSS pixel.
//
// Ported from the LiveCharts JSON spike (spec/Wasm/web/lvc-painter2.js there), where it was checked against real
// Skia (the oracle's BufferPainter) frame by frame; the comments below are the spike's.
//
// A frame is a Float32Array of ops, one op per SkiaSharp call: what the oracle's recorded SkiaSharpView writes, and
// what the Rust engine reproduces bit for bit.
// This painter replays each op with Skia's semantics on a CanvasRenderingContext2D; the reference painter is
// oracle/Shim/Painter/BufferPainter.cs (real SkiaSharp). Where Canvas 2D has no direct equivalent the Skia
// behaviour is rebuilt in JS (comments name the Skia function each part follows):
//   - Skia's paint model: the paint is not part of save/restore; style fill / stroke / stroke-and-fill,
//     hairlines (width 0), blend modes with Skia's bounded coverage semantics, non-antialiased rects and clips;
//   - paths are rebuilt as SkPath does (injected moveTo, relative verbs, the three arcTo forms, add-shape verbs,
//     SVG path data via SkParsePath); conics that come from arcs (ovals, round rects, arcTo) are emitted as
//     canvas ellipse() calls, which Chrome turns into the same SkPath conics (strokes then match Skia's), other
//     conics are cut into quads like Skia's scan converter (SkConic, device tolerance 1/4 px); the corner path
//     effect is SkCornerPathEffect;
//   - image filters: drop shadow / blur / merge / shadow-only drawn in a layer the size of the draw, with
//     ctx.filter blur (pixel-identical to Skia's blur image filter) and parameters mapped through the CTM as Skia
//     maps them;
//   - gradients: positions pinned as SkGradientShaderBase, unpremultiplied interpolation, tile modes
//     (repeat / mirror / decal) by expanding the stops over the drawn area, degenerate gradients;
//   - text: fillText of each glyph's character (or ligature) at its recorded position, rounded in float32 as
//     Skia's glyph painter rounds it (the whole run as one string when glyphs and characters do not map); fake
//     bold (Font.Embolden) approximated with a stroke;
//   - the CTM is kept in float32 with SkM44's operation order, so positions round like Skia's.
// Known limits (most warned once through options.onWarn): perspective matrices are drawn affine, anisotropic blur
// uses the mean sigma, Modulate draws as multiply, blend color filters other than Dst/DstIn/DstOut on gradients,
// difference clips with self-overlapping nonzero paths. Paint.antialias = false is honoured for rects and rect
// clips (the only non-AA draws SkiaSharpView makes); dither is ignored.
//
// Usage:  paint(ctx, float32Frame, dpr)   (also: new Painter().paint(...), a painter per canvas)
import { cssFont } from './text.js';

// ------------------------------------------------------------------ op codes (oracle/Shim/BufferFormat/BufferOps.cs)
const OP = {
  Begin: 1, Save: 2, Restore: 3, RestoreToCount: 4, Translate: 5, Scale: 6, Concat: 7, SetMatrix: 8,
  RotateDegrees: 9, ClipRect: 10, ClipPath: 11, Clear: 12, Skew: 13, Paint: 20,
  LinearGradient: 30, RadialGradient: 31, BlendColorFilter: 32, DropShadowFilter: 33, BlurFilter: 34,
  MergeFilter: 35, DashEffect: 36, CornerEffect: 37, Typeface: 38, Font: 39, Path: 40, DropShadowOnlyFilter: 41,
  DrawRect: 50, DrawRoundRect: 51, DrawOval: 52, DrawCircle: 53, DrawLine: 54, DrawPath: 55, DrawTextBlob: 56,
  DrawText: 57, DrawPaint: 58, DrawPoints: 59,
};
const PV = {
  MoveTo: 1, LineTo: 2, QuadTo: 3, ConicTo: 4, CubicTo: 5, Close: 6, ArcToOval: 7, ArcToTangent: 8, ArcToSvg: 9,
  AddCircle: 10, AddRect: 11, AddOval: 12, AddRoundRect: 13, Svg: 14, AddArc: 15, RMoveTo: 16, RLineTo: 17,
  RCubicTo: 18, RQuadTo: 19, Reset: 20,
};
// SkPaint::Style
const FILL = 0, STROKE = 1, STROKE_AND_FILL = 2;
// FontFlags
const F_SUBPIXEL = 1, F_EMBOLDEN = 4;

const f32 = Math.fround;
const CANVAS_SHADOWS = false;     // drop shadows with canvas shadow* instead of a layer + ctx.filter blur
const FINE_STROKE_CONICS = false; // stroke conics that are not arcs with finer quads than fills
const NEARLY_ZERO = 1 / 4096;                // SK_ScalarNearlyZero
const ROOT2_OVER_2 = f32(0.707106781);       // SK_ScalarRoot2Over2
const nearlyZero = x => Math.abs(x) <= NEARLY_ZERO;
const nearlyEqual = (a, b) => Math.abs(a - b) <= NEARLY_ZERO;
const sinSnap = r => { const v = f32(Math.sin(r)); return nearlyZero(v) ? 0 : v; }; // SkScalarSinSnapToZero
const cosSnap = r => { const v = f32(Math.cos(r)); return nearlyZero(v) ? 0 : v; }; // SkScalarCosSnapToZero

// ------------------------------------------------------------------ colors

const colorStrings = new Map();
/** CSS string of an unpremultiplied 0..255 color (cached). */
function css(r, g, b, a) {
  const key = ((r << 24) | (g << 16) | (b << 8) | a) >>> 0;
  let s = colorStrings.get(key);
  if (s === undefined) {
    s = a === 255 ? `rgb(${r},${g},${b})` : `rgba(${r},${g},${b},${a / 255})`;
    if (colorStrings.size > 4096) colorStrings.clear();
    colorStrings.set(key, s);
  }
  return s;
}

/**
 * SkBlendMode applied to one premultiplied color pair (src over dst), used for SkColorFilters::Blend on a
 * solid paint color, where Skia computes exactly this per pixel. Colors are [r, g, b, a] in 0..1 premultiplied.
 */
function blendPremul(mode, s, d) {
  const sa = s[3], da = d[3];
  const pd = (fs, fd) => [0, 1, 2, 3].map(i => s[i] * fs + d[i] * fd);
  const sep = f => { // separable blend modes: f(sc, dc, sa, da) = blended premul channel; alpha = src-over
    const out = [0, 1, 2].map(i => f(s[i], d[i], sa, da));
    out.push(sa + da - sa * da);
    return out;
  };
  switch (mode) {
    case 0: return [0, 0, 0, 0];                       // Clear
    case 1: return s.slice();                          // Src
    case 2: return d.slice();                          // Dst
    case 3: return pd(1, 1 - sa);                      // SrcOver
    case 4: return pd(1 - da, 1);                      // DstOver
    case 5: return pd(da, 0);                          // SrcIn
    case 6: return pd(0, sa);                          // DstIn
    case 7: return pd(1 - da, 0);                      // SrcOut
    case 8: return pd(0, 1 - sa);                      // DstOut
    case 9: return pd(da, 1 - sa);                     // SrcATop
    case 10: return pd(1 - da, sa);                    // DstATop
    case 11: return pd(1 - da, 1 - sa);                // Xor
    case 12: return [0, 1, 2, 3].map(i => Math.min(1, s[i] + d[i])); // Plus
    case 13: return [0, 1, 2, 3].map(i => s[i] * d[i]);             // Modulate
    case 14: return [0, 1, 2, 3].map(i => s[i] + d[i] - s[i] * d[i]); // Screen
    case 16: return sep((sc, dc) => sc + dc - Math.max(sc * da, dc * sa));   // Darken
    case 17: return sep((sc, dc) => sc + dc - Math.min(sc * da, dc * sa));   // Lighten
    case 22: return sep((sc, dc) => sc + dc - 2 * Math.min(sc * da, dc * sa)); // Difference
    case 23: return sep((sc, dc) => sc + dc - 2 * sc * dc);                  // Exclusion
    case 24: return sep((sc, dc) => sc * (1 - da) + dc * (1 - sa) + sc * dc); // Multiply
    default: return pd(1, 1 - sa); // the remaining non-separable modes: src-over (not used by SkiaSharpView)
  }
}

// SkBlendMode -> globalCompositeOperation. Skia applies every mode only where the draw has coverage; the
// canvas modes marked "unbounded" also change the destination outside the shape, so they go through a layer.
const COMPOSITE = [
  null, null, null, 'source-over', 'destination-over', 'source-in', 'destination-in', 'source-out',
  'destination-out', 'source-atop', 'destination-atop', 'xor', 'lighter', 'multiply', 'screen', 'overlay',
  'darken', 'lighten', 'color-dodge', 'color-burn', 'hard-light', 'soft-light', 'difference', 'exclusion',
  'multiply', 'hue', 'saturation', 'color', 'luminosity',
];
const UNBOUNDED = new Set([5, 6, 7, 10, 13]); // SrcIn, DstIn, SrcOut, DstATop, Modulate (approximated by multiply)

// ------------------------------------------------------------------ matrices ([a b c d e f], canvas order)

const mul = (m, n) => [ // m * n (n applied first)
  m[0] * n[0] + m[2] * n[1], m[1] * n[0] + m[3] * n[1],
  m[0] * n[2] + m[2] * n[3], m[1] * n[2] + m[3] * n[3],
  m[0] * n[4] + m[2] * n[5] + m[4], m[1] * n[4] + m[3] * n[5] + m[5],
];
function invert(m) {
  const det = m[0] * m[3] - m[1] * m[2];
  if (!det) return null;
  const id = 1 / det;
  return [m[3] * id, -m[1] * id, -m[2] * id, m[0] * id,
    (m[2] * m[5] - m[3] * m[4]) * id, (m[1] * m[4] - m[0] * m[5]) * id];
}
const mapX = (m, x, y) => m[0] * x + m[2] * y + m[4];
const mapY = (m, x, y) => m[1] * x + m[3] * y + m[5];
const axisAligned = m => m[1] === 0 && m[2] === 0;
/** SkMatrix (scaleX skewX transX skewY scaleY transY p0 p1 p2) -> canvas order; perspective is dropped. */
const fromSk = (f, i) => [f[i], f[i + 3], f[i + 1], f[i + 4], f[i + 2], f[i + 5]];

// ------------------------------------------------------------------ paths (SkPath semantics)

// Skia's verbs as stored in an SkPath
const V_MOVE = 0, V_LINE = 1, V_QUAD = 2, V_CONIC = 3, V_CUBIC = 4, V_CLOSE = 5;

/**
 * An SkPath rebuilt from its recorded calls: verbs, points, conic weights and fLastMoveToIndex, with the
 * same contour rules (SkPath::injectMoveToIfNeeded, close, getLastPt) so relative verbs and arcs continue
 * from the same points as in Skia.
 */
class SkPathModel {
  constructor() { this.reset(); }

  reset() {
    this.verbs = []; this.pts = []; this.ws = [];
    this.lastMoveTo = ~0; // fLastMoveToIndex: ~index after close (the next verb injects a moveTo there)
    this.hasConics = false; // conics that are not part of an arc: Path2D depends on the matrix
    // The elliptical arcs behind conics (addOval, arcTo...), emitted as canvas ellipse() calls: Chrome turns
    // them into the same SkPath conics (SkPath::arcTo), which matters for strokes (Skia strokes conics, not
    // quads). conicArc[k] = index into arcs of conic k, or -1.
    this.arcs = []; this.conicArc = [];
  }

  /** Records an arc (ellipse center, radii, rotation, start/end angles in radians) for the next conics. */
  arc(cx, cy, rx, ry, rot, a0, a1, ccw) { this.arcs.push({ cx, cy, rx, ry, rot, a0, a1, ccw, broken: false }); return this.arcs.length - 1; }

  /** The quarter arc of an axis-aligned ellipse drawn by a conic p0 -> corner -> p2 (rrect corners). */
  quarterArc(x0, y0, kx, ky, x2, y2, ccw) {
    const cx = x0 + x2 - kx, cy = y0 + y2 - ky, rx = Math.abs(kx - cx), ry = Math.abs(ky - cy);
    if (!rx || !ry) return -1;
    return this.arc(cx, cy, rx, ry, 0, Math.atan2((y0 - cy) / ry, (x0 - cx) / rx), Math.atan2((y2 - cy) / ry, (x2 - cx) / rx), ccw);
  }

  lastPt() { // SkPath::getLastPt: the last stored point, (0,0) when empty
    const n = this.pts.length;
    return n ? [this.pts[n - 2], this.pts[n - 1]] : [0, 0];
  }
  setLastPt(x, y) { const n = this.pts.length; if (!n) this.moveTo(x, y); else { this.pts[n - 2] = x; this.pts[n - 1] = y; } }

  moveTo(x, y) { this.lastMoveTo = this.pts.length >> 1; this.verbs.push(V_MOVE); this.pts.push(x, y); }
  injectMoveToIfNeeded() {
    if (this.lastMoveTo < 0) {
      let x = 0, y = 0;
      if (this.verbs.length) { const i = ~this.lastMoveTo; x = this.pts[2 * i]; y = this.pts[2 * i + 1]; }
      this.moveTo(x, y);
    }
  }
  lineTo(x, y) { this.injectMoveToIfNeeded(); this.verbs.push(V_LINE); this.pts.push(x, y); }
  quadTo(x1, y1, x2, y2) { this.injectMoveToIfNeeded(); this.verbs.push(V_QUAD); this.pts.push(x1, y1, x2, y2); }
  conicTo(x1, y1, x2, y2, w, arc = -1) {
    // SkPath::conicTo: w <= 0 (or NaN) -> line, infinite -> two lines, 1 -> quad
    if (!(w > 0) || !isFinite(w) || w === 1) {
      if (arc >= 0) this.arcs[arc].broken = true;
      if (!(w > 0)) return this.lineTo(x2, y2);
      if (!isFinite(w)) { this.lineTo(x1, y1); return this.lineTo(x2, y2); }
      return this.quadTo(x1, y1, x2, y2);
    }
    this.injectMoveToIfNeeded();
    this.verbs.push(V_CONIC); this.pts.push(x1, y1, x2, y2); this.ws.push(w); this.conicArc.push(arc);
    if (arc < 0) this.hasConics = true;
  }
  cubicTo(x1, y1, x2, y2, x3, y3) { this.injectMoveToIfNeeded(); this.verbs.push(V_CUBIC); this.pts.push(x1, y1, x2, y2, x3, y3); }
  close() {
    const n = this.verbs.length;
    if (n && this.verbs[n - 1] !== V_CLOSE) this.verbs.push(V_CLOSE);
    if (this.lastMoveTo >= 0) this.lastMoveTo = ~this.lastMoveTo;
  }

  // relative verbs (SkPath::rMoveTo...): offsets from the last point
  rMoveTo(dx, dy) { const [x, y] = this.lastPt(); this.moveTo(x + dx, y + dy); }
  rLineTo(dx, dy) { this.injectMoveToIfNeeded(); const [x, y] = this.lastPt(); this.lineTo(x + dx, y + dy); }
  rQuadTo(a, b, c, d) { this.injectMoveToIfNeeded(); const [x, y] = this.lastPt(); this.quadTo(x + a, y + b, x + c, y + d); }
  rCubicTo(a, b, c, d, e, f) {
    this.injectMoveToIfNeeded(); const [x, y] = this.lastPt();
    this.cubicTo(x + a, y + b, x + c, y + d, x + e, y + f);
  }

  addPath(src) { // SkPath::addPath(src, kAppend_AddPathMode)
    if (!src.verbs.length) return;
    const base = this.pts.length >> 1;
    for (const v of src.verbs) this.verbs.push(v);
    for (const p of src.pts) this.pts.push(p);
    for (const w of src.ws) this.ws.push(w);
    const arcBase = this.arcs.length;
    for (const a of src.arcs) this.arcs.push({ ...a });
    for (const k of src.conicArc) this.conicArc.push(k < 0 ? k : k + arcBase);
    this.hasConics = this.hasConics || src.hasConics;
    // fLastMoveToIndex = src's + this->countPoints() (what SkPath m88 computes; for a closed src the index is
    // kept negative, so the next verb injects a moveTo at point ~index, measured as checked against SkiaSharp)
    const idx = src.lastMoveTo + base;
    this.lastMoveTo = src.lastMoveTo >= 0 || idx < 0 ? idx : ~idx;
  }

  /** SkPath::arcTo(oval, startAngle, sweepAngle, forceMoveTo), with Skia's unit-vector arc (exact port). */
  arcToOval(l, t, r, b, startAngle, sweepAngle, forceMoveTo) {
    const w = f32(r - l), h = f32(b - t);
    if (w < 0 || h < 0) return;
    if (!this.verbs.length) forceMoveTo = true;
    const cx = f32((l + r) * 0.5), cy = f32((t + b) * 0.5);
    // arc_is_lone_point
    if (sweepAngle === 0 && (startAngle === 0 || startAngle === 360)) return forceMoveTo ? this.moveTo(r, cy) : this.lineTo(r, cy);
    if (w === 0 && h === 0) return forceMoveTo ? this.moveTo(r, t) : this.lineTo(r, t);
    const addPt = (x, y) => {
      if (forceMoveTo) this.moveTo(x, y);
      else {
        const n = this.pts.length;
        if (!n || !nearlyEqual(this.pts[n - 2], x) || !nearlyEqual(this.pts[n - 1], y)) this.lineTo(x, y);
      }
    };
    // angles_to_unit_vectors
    const startRad = f32(startAngle * (Math.PI / 180));
    let stopRad = f32((startAngle + sweepAngle) * (Math.PI / 180));
    const sx = cosSnap(startRad), sy = sinSnap(startRad);
    let ex = cosSnap(stopRad), ey = sinSnap(stopRad);
    if (sx === ex && sy === ey) {
      const sw = Math.abs(sweepAngle);
      if (sw < 360 && sw > 359) {
        const delta = Math.sign(sweepAngle) / 512;
        do { stopRad -= delta; ex = cosSnap(stopRad); ey = sinSnap(stopRad); } while (sx === ex && sy === ey);
      }
    }
    const cw = sweepAngle > 0;
    const rx = f32(w / 2), ry = f32(h / 2);
    if (sx === ex && sy === ey) { // sweep too small for unit vectors: a single point at the end angle
      const end = (startAngle + sweepAngle) * (Math.PI / 180);
      return addPt(cx + rx * Math.cos(end), cy + ry * Math.sin(end));
    }
    const conics = buildUnitArc(sx, sy, ex, ey, cw);
    // build_arc_conics: unit circle -> oval
    const mx = x => cx + rx * x, my = y => cy + ry * y;
    if (!conics) return addPt(mx(ex), my(ey));
    addPt(mx(conics[0]), my(conics[1]));
    // the same arc for canvas: from the start vector to the stop vector in the sweep direction
    let sweep = Math.atan2(sx * ey - sy * ex, sx * ex + sy * ey);
    if (cw && sweep <= 0) sweep += 2 * Math.PI; else if (!cw && sweep >= 0) sweep -= 2 * Math.PI;
    const a0 = Math.atan2(sy, sx);
    const arc = rx > 0 && ry > 0 ? this.arc(cx, cy, rx, ry, 0, a0, a0 + sweep, !cw) : -1;
    for (let i = 0; i < conics.length; i += 7) {
      this.conicTo(mx(conics[i + 2]), my(conics[i + 3]), mx(conics[i + 4]), my(conics[i + 5]), conics[i + 6], arc);
    }
  }

  /** SkPath::addArc(oval, startAngle, sweepAngle): a full sweep from a quadrant start is an oval. */
  addArc(l, t, r, b, startAngle, sweepAngle) {
    if (!(r > l && b > t) || sweepAngle === 0) return; // oval.isEmpty()
    if (sweepAngle >= 360 || sweepAngle <= -360) {
      const s90 = startAngle / 90, s90i = Math.floor(s90 + 0.5);
      if (nearlyEqual(s90 - s90i, 0)) {
        let startIndex = (s90i + 1) % 4;
        if (startIndex < 0) startIndex += 4;
        return this.addOval(l, t, r, b, sweepAngle > 0 ? 0 : 1, startIndex);
      }
    }
    this.arcToOval(l, t, r, b, startAngle, sweepAngle, true);
  }

  /** SkPath::arcTo(x1, y1, x2, y2, radius): the PostScript arct tangent arc. */
  arcToTangent(x1, y1, x2, y2, radius) {
    this.injectMoveToIfNeeded();
    if (radius === 0) return this.lineTo(x1, y1);
    const [px, py] = this.lastPt();
    let bx = x1 - px, by = y1 - py, ax = x2 - x1, ay = y2 - y1; // double precision, as SkDVector
    const lb = Math.hypot(bx, by), la = Math.hypot(ax, ay);
    bx /= lb; by /= lb; ax /= la; ay /= la;
    const cosh = bx * ax + by * ay;
    const sinh = bx * ay - by * ax;
    if (!isFinite(bx) || !isFinite(by) || !isFinite(ax) || !isFinite(ay) || nearlyZero(f32(sinh))) return this.lineTo(x1, y1);
    const dist = Math.abs(f32(radius * (1 - cosh) / sinh));
    this.lineTo(x1 - dist * f32(bx), y1 - dist * f32(by));
    const weight = Math.sqrt(f32(0.5 + cosh * 0.5));
    // the circle of the arc: center one radius from the tangent point, on the inside of the turn
    const t0x = x1 - dist * f32(bx), t0y = y1 - dist * f32(by), t1x = x1 + f32(ax) * dist, t1y = y1 + f32(ay) * dist;
    const r = Math.abs(radius), nx = sinh > 0 ? -by : by, ny = sinh > 0 ? bx : -bx;
    const ccx = t0x + nx * r, ccy = t0y + ny * r;
    const arc = this.arc(ccx, ccy, r, r, 0, Math.atan2(t0y - ccy, t0x - ccx), Math.atan2(t1y - ccy, t1x - ccx), sinh < 0);
    this.conicTo(x1, y1, t1x, t1y, weight, arc);
  }

  /** SkPath::arcTo(rx, ry, xAxisRotate, largeArc, sweep, x, y): the SVG arc as conics (port of Skia m88,
   *  same as the shim's PathGeometry.SvgArcTo). */
  arcToSvg(rx, ry, angle, large, sweep, x, y) {
    this.injectMoveToIfNeeded();
    const [p0x, p0y] = this.lastPt();
    if (!rx || !ry) return this.lineTo(x, y);
    if (p0x === x && p0y === y) return this.lineTo(x, y);
    rx = Math.abs(rx); ry = Math.abs(ry);
    const midX = f32((p0x - x) * 0.5), midY = f32((p0y - y) * 0.5);
    let rot = rotation(-angle);
    const tmx = f32(rot[0] * midX + rot[2] * midY), tmy = f32(rot[1] * midX + rot[3] * midY);
    const radiiScale = f32(f32(tmx * tmx) / f32(rx * rx) + f32(tmy * tmy) / f32(ry * ry));
    if (radiiScale > 1) { const s = f32(Math.sqrt(radiiScale)); rx = f32(rx * s); ry = f32(ry * s); }
    // pointTransform = scale(1/rx, 1/ry) * rotate(-angle)
    const sxi = f32(1 / rx), syi = f32(1 / ry);
    const pt = [f32(rot[0] * sxi), f32(rot[1] * syi), f32(rot[2] * sxi), f32(rot[3] * syi)];
    const u0x = f32(pt[0] * p0x + pt[2] * p0y), u0y = f32(pt[1] * p0x + pt[3] * p0y);
    const u1x = f32(pt[0] * x + pt[2] * y), u1y = f32(pt[1] * x + pt[3] * y);
    let dx = f32(u1x - u0x), dy = f32(u1y - u0y);
    const d = f32(dx * dx + dy * dy);
    let scale = f32(Math.sqrt(Math.max(f32(1 / d) - 0.25, 0)));
    if ((sweep === 1) !== (large === 1)) scale = -scale; // CCW != large
    dx = f32(dx * scale); dy = f32(dy * scale);
    const cx = f32(f32((u0x + u1x) * 0.5) - dy), cy = f32(f32((u0y + u1y) * 0.5) + dx);
    const theta1 = f32(Math.atan2(f32(u0y - cy), f32(u0x - cx)));
    const theta2 = f32(Math.atan2(f32(u1y - cy), f32(u1x - cx)));
    let thetaArc = f32(theta2 - theta1);
    const PI = f32(3.14159265);
    if (thetaArc < 0 && sweep === 0) thetaArc = f32(thetaArc + PI * 2);
    else if (thetaArc > 0 && sweep !== 0) thetaArc = f32(thetaArc - PI * 2);
    if (Math.abs(thetaArc) < PI / 1e6) return this.lineTo(x, y);
    rot = rotation(angle); // pointTransform = rotate(angle) * scale(rx, ry)
    const m = [f32(rot[0] * rx), f32(rot[1] * rx), f32(rot[2] * ry), f32(rot[3] * ry)];
    const segments = Math.ceil(Math.abs(f32(thetaArc / f32(2 * PI / 3))));
    const thetaWidth = f32(thetaArc / segments);
    const t = f32(Math.tan(f32(0.5 * thetaWidth)));
    if (!isFinite(t)) return;
    let start = theta1;
    const w = f32(Math.sqrt(f32(0.5 + f32(Math.cos(thetaWidth)) * 0.5)));
    const isInt = s => s === Math.floor(s);
    const expectIntegers = nearlyZero(f32(PI / 2 - Math.abs(thetaWidth))) && isInt(rx) && isInt(ry) && isInt(x) && isInt(y);
    const round = v => Math.floor(v + 0.5);
    // the whole arc for canvas: the rotated ellipse around the mapped unit-space center
    const arc = this.arc(m[0] * cx + m[2] * cy, m[1] * cx + m[3] * cy, rx, ry, angle * Math.PI / 180, theta1, theta1 + thetaArc, thetaArc < 0);
    for (let i = 0; i < segments; i++) {
      const end = f32(start + thetaWidth);
      const se = sinSnap(end), ce = cosSnap(end);
      const q1x = f32(ce + cx), q1y = f32(se + cy);
      const q0x = f32(q1x + f32(t * se)), q0y = f32(q1y - f32(t * ce));
      let m0x = f32(m[0] * q0x + m[2] * q0y), m0y = f32(m[1] * q0x + m[3] * q0y);
      let m1x = f32(m[0] * q1x + m[2] * q1y), m1y = f32(m[1] * q1x + m[3] * q1y);
      if (expectIntegers) { m0x = round(m0x); m0y = round(m0y); m1x = round(m1x); m1y = round(m1y); }
      this.conicTo(m0x, m0y, m1x, m1y, w, arc);
      start = end;
    }
    this.setLastPt(x, y);
  }

  /** SkPath::addRect(rect, dir, startIndex) */
  addRect(l, t, r, b, dir, start = 0) {
    const p = [l, t, r, t, r, b, l, b];
    this.moveTo(p[2 * start], p[2 * start + 1]);
    for (let k = 1; k < 4; k++) {
      const i = dir === 0 ? (start + k) % 4 : (start - k + 4) % 4;
      this.lineTo(p[2 * i], p[2 * i + 1]);
    }
    this.close();
  }

  /** SkPath::addOval(oval, dir, startIndex): four quarter conics (weight sqrt(2)/2). */
  addOval(l, t, r, b, dir, start = 1) {
    const cx = f32((l + r) * 0.5), cy = f32((t + b) * 0.5);
    const ov = [cx, t, r, cy, cx, b, l, cy];                 // SkPath_OvalPointIterator
    const rc = [l, t, r, t, r, b, l, b];                     // SkPath_RectPointIterator
    const step = dir === 0 ? 1 : 3;
    let oi = start, ri = start + (dir === 0 ? 0 : 1);
    this.moveTo(ov[2 * oi], ov[2 * oi + 1]);
    const rx = (r - l) / 2, ry = (b - t) / 2, a0 = (start - 1) * Math.PI / 2;
    const arc = rx > 0 && ry > 0 ? this.arc(cx, cy, rx, ry, 0, a0, a0 + (dir === 0 ? 2 : -2) * Math.PI, dir !== 0) : -1;
    for (let k = 0; k < 4; k++) {
      ri = (ri + step) % 4; oi = (oi + step) % 4;
      this.conicTo(rc[2 * ri], rc[2 * ri + 1], ov[2 * oi], ov[2 * oi + 1], ROOT2_OVER_2, arc);
    }
    this.close();
  }

  /** SkPath::addCircle */
  addCircle(cx, cy, r, dir) { if (r > 0) this.addOval(f32(cx - r), f32(cy - r), f32(cx + r), f32(cy + r), dir); }

  /** SkPath::addRoundRect(rect, rx, ry, dir) = SkRRect::setRectXY + SkPath::addRRect (start 6 CW / 7 CCW). */
  addRoundRect(l, t, r, b, rx, ry, dir) {
    if (rx < 0 || ry < 0) return;
    const rr = rrect(l, t, r, b, rx, ry);
    const start = dir === 0 ? 6 : 7;
    if (rr.type === 'rect' || rr.type === 'empty') return this.addRect(rr.l, rr.t, rr.r, rr.b, dir, (start + 1) >> 1);
    if (rr.type === 'oval') return this.addOval(rr.l, rr.t, rr.r, rr.b, dir, start >> 1);
    const { l: L, t: T, r: R, b: B, rx: X, ry: Y } = rr;
    const pts = [L + X, T, R - X, T, R, T + Y, R, B - Y, R - X, B, L + X, B, L, B - Y, L, T + Y]; // SkPath_RRectPointIterator
    const rc = [L, T, R, T, R, B, L, B];
    const step8 = dir === 0 ? 1 : 7, step4 = dir === 0 ? 1 : 3;
    let pi = start, ri = (start >> 1) + (dir === 0 ? 0 : 1);
    const startsWithConic = ((start & 1) === 1) === (dir === 0);
    const nextP = () => { pi = (pi + step8) % 8; return [pts[2 * pi], pts[2 * pi + 1]]; };
    const nextR = () => { ri = (ri + step4) % 4; return [rc[2 * ri], rc[2 * ri + 1]]; };
    this.moveTo(pts[2 * pi], pts[2 * pi + 1]);
    const conic = () => {
      const [x0, y0] = this.lastPt(), c = nextR(), p = nextP();
      this.conicTo(c[0], c[1], p[0], p[1], ROOT2_OVER_2, this.quarterArc(x0, y0, c[0], c[1], p[0], p[1], dir !== 0));
    };
    if (startsWithConic) {
      for (let i = 0; i < 3; i++) { conic(); const p = nextP(); this.lineTo(p[0], p[1]); }
      conic();
    } else {
      for (let i = 0; i < 4; i++) { const p = nextP(); this.lineTo(p[0], p[1]); conic(); }
    }
    this.close();
  }
}

/** SkRRect::setRectXY: sorted rect, radii scaled down to fit, and the resulting type. */
function rrect(l, t, r, b, rx, ry) {
  const L = Math.min(l, r), R = Math.max(l, r), T = Math.min(t, b), B = Math.max(t, b);
  const w = f32(R - L), h = f32(B - T);
  if (!(w > 0 && h > 0)) return { type: 'empty', l: L, t: T, r: R, b: B, rx: 0, ry: 0 };
  if (!isFinite(rx) || !isFinite(ry)) rx = ry = 0;
  if (w < rx + rx || h < ry + ry) {
    const s = Math.min(w / (rx + rx), h / (ry + ry));
    rx = f32(rx * s); ry = f32(ry * s);
  }
  if (rx <= 0 || ry <= 0) return { type: 'rect', l: L, t: T, r: R, b: B, rx: 0, ry: 0 };
  const type = rx >= w / 2 && ry >= h / 2 ? 'oval' : 'simple';
  return { type, l: L, t: T, r: R, b: B, rx, ry };
}

/** SkMatrix::setRotate(degrees) linear part [a b c d] (sin/cos snapped to zero, as SkMatrix does). */
function rotation(deg) {
  const rad = f32(deg * f32(3.14159265 / 180));
  const s = sinSnap(rad), c = cosSnap(rad);
  return [c, s, -s, c];
}

/**
 * SkConic::BuildUnitArc: the arc on the unit circle from vector (sx, sy) to (ex, ey) in the given direction as
 * up to 5 conics, flattened [p0x p0y p1x p1y p2x p2y w ...]; null when the vectors coincide.
 */
function buildUnitArc(sx, sy, ex, ey, cw) {
  const x = f32(sx * ex + sy * ey);  // dot
  let y = f32(sx * ey - sy * ex);    // cross
  const absY = Math.abs(y);
  if (absY <= NEARLY_ZERO && x > 0 && ((y >= 0 && cw) || (y <= 0 && !cw))) return null;
  if (!cw) y = -y;
  let quadrant = 0;
  if (y === 0) quadrant = 2;
  else if (x === 0) quadrant = y > 0 ? 1 : 3;
  else { if (y < 0) quadrant += 2; if ((x < 0) !== (y < 0)) quadrant += 1; }
  const Q = [1, 0, 1, 1, 0, 1, -1, 1, -1, 0, -1, -1, 0, -1, 1, -1, 1, 0];
  const out = [];
  for (let i = 0; i < quadrant; i++) {
    out.push(Q[4 * i], Q[4 * i + 1], Q[4 * i + 2], Q[4 * i + 3], Q[4 * i + 4], Q[4 * i + 5], ROOT2_OVER_2);
  }
  const lqx = Q[4 * quadrant], lqy = Q[4 * quadrant + 1];
  const dot = f32(lqx * x + lqy * y);
  if (dot < 1) {
    let ox = f32(lqx + x), oy = f32(lqy + y);
    const cosThetaOver2 = f32(Math.sqrt(f32((1 + dot) / 2)));
    const len = Math.hypot(ox, oy), want = f32(1 / cosThetaOver2);
    ox = f32(ox * want / len); oy = f32(oy * want / len);
    // SkPointPriv::EqualsWithinTolerance(lastQ, offCurve)
    if (!(nearlyZero(lqx - ox) && nearlyZero(lqy - oy))) out.push(lqx, lqy, ox, oy, x, y, cosThetaOver2);
  }
  // matrix = setSinCos(start) [* preScale(1, -1) for CCW]
  const ys = cw ? 1 : -1;
  for (let i = 0; i < out.length; i += 7) {
    for (let k = 0; k < 6; k += 2) {
      const px = out[i + k], py = out[i + k + 1] * ys;
      out[i + k] = f32(sx * px - sy * py);
      out[i + k + 1] = f32(sy * px + sx * py);
    }
  }
  return out;
}

// ---------------------------------------------------------------- SVG path data (SkParsePath::FromSVGString)

/** Parses SVG path data as Skia does (port of the shim's PathGeometry.ParseSvg); null when invalid. */
function parseSvg(s) {
  const p = new SkPathModel();
  const isWs = c => c >= 1 && c <= 32;
  const code = i => s.charCodeAt(i);
  const skipWs = i => { if (i < 0) return i; while (i < s.length && isWs(code(i))) i++; return i; };
  const skipSep = i => { if (i < 0) return i; while (i < s.length && (isWs(code(i)) || s[i] === ',')) i++; return i; };
  const isDigit = c => c >= '0' && c <= '9';
  const scalar = i => { // strtod after whitespace, cast to float
    if (i < 0) return [-1, 0];
    i = skipWs(i);
    const st = i; let j = i, digits = 0;
    if (j < s.length && (s[j] === '+' || s[j] === '-')) j++;
    while (j < s.length && isDigit(s[j])) { j++; digits++; }
    if (j < s.length && s[j] === '.') { j++; while (j < s.length && isDigit(s[j])) { j++; digits++; } }
    if (!digits) return [-1, 0];
    if (j < s.length && (s[j] === 'e' || s[j] === 'E')) {
      let k = j + 1, ed = 0;
      if (k < s.length && (s[k] === '+' || s[k] === '-')) k++;
      while (k < s.length && isDigit(s[k])) { k++; ed++; }
      if (ed) j = k;
    }
    return [j, f32(parseFloat(s.slice(st, j)))];
  };
  const findScalar = (i, rel, base) => { let v; [i, v] = scalar(i); if (i < 0) return [-1, 0]; if (rel) v = f32(v + base); return [skipSep(i), v]; };
  const findPoints = (i, count, rel, cx, cy) => {
    const vals = [];
    for (let k = 0, n = count * 2; ; k++) {
      let v; [i, v] = scalar(i); vals.push(v);
      if (--n === 0 || i < 0) break;
      i = skipSep(i);
    }
    const pts = [];
    for (let k = 0; k < count; k++) {
      let x = vals[2 * k] ?? 0, y = vals[2 * k + 1] ?? 0;
      if (rel) { x = f32(x + cx); y = f32(y + cy); }
      pts.push([x, y]);
    }
    return [i, pts];
  };
  const findFlag = i => {
    i = skipWs(i);
    if (i < 0 || i >= s.length || (s[i] !== '0' && s[i] !== '1')) return [-1, false];
    return [skipSep(i + 1), s[i] !== '0'];
  };
  let i = 0, op = '', prev = '', rel = false;
  let c = [0, 0], first = [0, 0], lastc = [0, 0];
  for (; ;) {
    if (i < 0) return null;
    i = skipWs(i);
    if (i >= s.length) break;
    const ch = s[i];
    if (isDigit(ch) || ch === '-' || ch === '+' || ch === '.') { if (!op) return null; }
    else if (isWs(code(i)) || ch === ',') i = skipSep(i);
    else {
      op = ch; rel = false;
      if (op >= 'a' && op <= 'z') { op = op.toUpperCase(); rel = true; }
      i = skipSep(i + 1);
    }
    let pts;
    switch (op) {
      case 'M': [i, pts] = findPoints(i, 1, rel, c[0], c[1]); p.moveTo(...pts[0]); prev = ''; op = 'L'; c = pts[0]; break;
      case 'L': [i, pts] = findPoints(i, 1, rel, c[0], c[1]); p.lineTo(...pts[0]); c = pts[0]; break;
      case 'H': { let x; [i, x] = findScalar(i, rel, c[0]); p.lineTo(x, c[1]); c = [x, c[1]]; break; }
      case 'V': { let y; [i, y] = findScalar(i, rel, c[1]); p.lineTo(c[0], y); c = [c[0], y]; break; }
      case 'C': [i, pts] = findPoints(i, 3, rel, c[0], c[1]); p.cubicTo(...pts[0], ...pts[1], ...pts[2]); lastc = pts[1]; c = pts[2]; break;
      case 'S': {
        [i, pts] = findPoints(i, 2, rel, c[0], c[1]);
        let p0 = c;
        if (prev === 'C' || prev === 'S') p0 = [f32(c[0] - f32(lastc[0] - c[0])), f32(c[1] - f32(lastc[1] - c[1]))];
        p.cubicTo(...p0, ...pts[0], ...pts[1]); lastc = pts[0]; c = pts[1]; break;
      }
      case 'Q': [i, pts] = findPoints(i, 2, rel, c[0], c[1]); p.quadTo(...pts[0], ...pts[1]); lastc = pts[0]; c = pts[1]; break;
      case 'T': {
        [i, pts] = findPoints(i, 1, rel, c[0], c[1]);
        let p0 = c;
        if (prev === 'Q' || prev === 'T') p0 = [f32(c[0] - f32(lastc[0] - c[0])), f32(c[1] - f32(lastc[1] - c[1]))];
        p.quadTo(...p0, ...pts[0]); lastc = p0; c = pts[0]; break;
      }
      case 'A': {
        let radii, angle, large, sw;
        [i, radii] = findPoints(i, 1, false, 0, 0);
        if (i >= 0) i = skipSep(i);
        if (i >= 0) [i, angle] = findScalar(i, false, 0);
        if (i >= 0) i = skipSep(i);
        if (i >= 0) [i, large] = findFlag(i);
        if (i >= 0) i = skipSep(i);
        if (i >= 0) [i, sw] = findFlag(i);
        if (i >= 0) i = skipSep(i);
        if (i >= 0) [i, pts] = findPoints(i, 1, rel, c[0], c[1]);
        if (i >= 0) {
          p.arcToSvg(radii[0][0], radii[0][1], angle, large ? 1 : 0, sw ? 0 : 1, pts[0][0], pts[0][1]);
          c = p.lastPt();
        }
        break;
      }
      case 'Z': p.close(); c = first; break;
      case '~': [i, pts] = findPoints(i, 2, false, 0, 0); p.moveTo(...pts[0]); p.lineTo(...pts[1]); break;
      default: return null;
    }
    if (prev === '') first = c;
    prev = op;
  }
  return p;
}

// ---------------------------------------------------------------- path -> Path2D

/**
 * SkConic::computeQuadPOW2 on the device-space conic (only the linear part of the matrix matters). Fills use
 * Skia's scan-converter tolerance (1/4 px, at most 2^5 quads), so the quads are the ones Skia fills. Strokes
 * get a finer tolerance: Skia strokes the conic itself, the canvas strokes our quads.
 */
function conicPow2(m, x0, y0, x1, y1, x2, y2, w, stroke) {
  const a = w - 1, k = a / (4 * (2 + a));
  const lx = x0 - 2 * x1 + x2, ly = y0 - 2 * y1 + y2;
  const x = k * (m[0] * lx + m[2] * ly), y = k * (m[1] * lx + m[3] * ly);
  const tol = stroke && FINE_STROKE_CONICS ? 1 / 256 : 0.25, max = stroke && FINE_STROKE_CONICS ? 8 : 5;
  let error = Math.sqrt(x * x + y * y), pow2 = 0;
  for (; pow2 < max; pow2++) { if (error <= tol) break; error *= 0.25; }
  return pow2;
}

/** SkConic::chopIntoQuadsPOW2 (subdivide + chop with Skia's y-monotonic fix-ups), emitting quads. */
function conicToQuads(out, x0, y0, x1, y1, x2, y2, w, level) {
  if (level === 0) { out.quadraticCurveTo(x1, y1, x2, y2); return; }
  // SkConic::chop
  const scale = 1 / (1 + w), nw = Math.sqrt(0.5 + w * 0.5);
  const wx = w * x1, wy = w * y1;
  let mx = (x0 + 2 * wx + x2) * scale * 0.5, my = (y0 + 2 * wy + y2) * scale * 0.5;
  const ax = (x0 + wx) * scale; let ay = (y0 + wy) * scale;
  const bx = (wx + x2) * scale; let by = (wy + y2) * scale;
  const between = (a, b, c) => (a - b) * (c - b) <= 0;
  if (between(y0, y1, y2)) {
    if (!between(y0, my, y2)) my = Math.abs(my - y0) < Math.abs(my - y2) ? y0 : y2;
    if (!between(y0, ay, my)) ay = y0;
    if (!between(my, by, y2)) by = y2;
  }
  conicToQuads(out, x0, y0, ax, ay, mx, my, nw, level - 1);
  conicToQuads(out, mx, my, bx, by, x2, y2, nw, level - 1);
}

/**
 * Builds a Path2D from the model: conics of an arc become one ellipse() (Chrome rebuilds the same conics),
 * other conics become quads for the device matrix m (linear part).
 */
function toPath2D(model, m, stroke) {
  const p2 = new Path2D();
  const { verbs, pts, ws, arcs, conicArc } = model;
  let pi = 0, wi = 0, lx = 0, ly = 0, emitted = -1;
  for (const v of verbs) {
    switch (v) {
      case V_MOVE: lx = pts[pi]; ly = pts[pi + 1]; p2.moveTo(lx, ly); pi += 2; break;
      case V_LINE: lx = pts[pi]; ly = pts[pi + 1]; p2.lineTo(lx, ly); pi += 2; break;
      case V_QUAD: p2.quadraticCurveTo(pts[pi], pts[pi + 1], lx = pts[pi + 2], ly = pts[pi + 3]); pi += 4; break;
      case V_CONIC: {
        const k = conicArc[wi], w = ws[wi++];
        const x1 = pts[pi], y1 = pts[pi + 1], x2 = pts[pi + 2], y2 = pts[pi + 3];
        if (k >= 0 && !arcs[k].broken) {
          if (k !== emitted) { const a = arcs[k]; p2.ellipse(a.cx, a.cy, a.rx, a.ry, a.rot, a.a0, a.a1, a.ccw); emitted = k; }
        } else conicToQuads(p2, lx, ly, x1, y1, x2, y2, w, conicPow2(m, lx, ly, x1, y1, x2, y2, w, stroke));
        lx = x2; ly = y2; pi += 4; break;
      }
      case V_CUBIC:
        p2.bezierCurveTo(pts[pi], pts[pi + 1], pts[pi + 2], pts[pi + 3], lx = pts[pi + 4], ly = pts[pi + 5]); pi += 6; break;
      case V_CLOSE: p2.closePath(); break;
    }
  }
  return p2;
}

/** SkCornerPathEffect::onFilterPath: rounds the corners between line segments with quads. */
function cornerPath(src, radius) {
  if (!(radius > 0)) return src;
  const dst = new SkPathModel();
  const { verbs, pts, ws } = src;
  // walk the path like SkPath::Iter(path, false): a close emits the closing line first when needed
  const segs = [];
  let pi = 0, wi = 0, mx = 0, my = 0, lx = 0, ly = 0;
  for (let k = 0; k < verbs.length; k++) {
    const v = verbs[k];
    switch (v) {
      case V_MOVE: {
        mx = lx = pts[pi]; my = ly = pts[pi + 1]; pi += 2;
        let closed = false; // SkPath::Iter::isClosedContour
        for (let j = k + 1; j < verbs.length && verbs[j] !== V_MOVE; j++) if (verbs[j] === V_CLOSE) { closed = true; break; }
        segs.push([V_MOVE, mx, my, closed]); break;
      }
      case V_LINE: segs.push([V_LINE, lx, ly, pts[pi], pts[pi + 1]]); lx = pts[pi]; ly = pts[pi + 1]; pi += 2; break;
      case V_QUAD: segs.push([V_QUAD, lx, ly, pts[pi], pts[pi + 1], pts[pi + 2], pts[pi + 3]]); lx = pts[pi + 2]; ly = pts[pi + 3]; pi += 4; break;
      case V_CONIC: segs.push([V_CONIC, lx, ly, pts[pi], pts[pi + 1], pts[pi + 2], pts[pi + 3], ws[wi++]]); lx = pts[pi + 2]; ly = pts[pi + 3]; pi += 4; break;
      case V_CUBIC: segs.push([V_CUBIC, lx, ly, pts[pi], pts[pi + 1], pts[pi + 2], pts[pi + 3], pts[pi + 4], pts[pi + 5]]); lx = pts[pi + 4]; ly = pts[pi + 5]; pi += 6; break;
      case V_CLOSE:
        if (lx !== mx || ly !== my) segs.push([V_LINE, lx, ly, mx, my]);
        segs.push([V_CLOSE]); lx = mx; ly = my; break;
    }
  }
  let prevVerb = -1, prevIsValid = true;
  let moveX = 0, moveY = 0, lastX = 0, lastY = 0, fsx = 0, fsy = 0, sx = 0, sy = 0;
  const step = (ax, ay, bx, by) => { // ComputeStep
    const dist = Math.hypot(bx - ax, by - ay);
    sx = bx - ax; sy = by - ay;
    if (dist <= radius * 2) { sx *= 0.5; sy *= 0.5; return false; }
    sx *= radius / dist; sy *= radius / dist; return true;
  };
  for (const s of segs) {
    const v = s[0];
    switch (v) {
      case V_MOVE:
        if (prevVerb === V_LINE) dst.lineTo(lastX, lastY);
        if (s[3]) { moveX = s[1]; moveY = s[2]; prevIsValid = false; } else { dst.moveTo(s[1], s[2]); prevIsValid = true; }
        break;
      case V_LINE: {
        const draw = step(s[1], s[2], s[3], s[4]);
        if (!prevIsValid) { dst.moveTo(moveX + sx, moveY + sy); prevIsValid = true; }
        else dst.quadTo(s[1], s[2], s[1] + sx, s[2] + sy);
        if (draw) dst.lineTo(s[3] - sx, s[4] - sy);
        lastX = s[3]; lastY = s[4]; prevIsValid = true; break;
      }
      case V_QUAD: case V_CONIC: case V_CUBIC: {
        if (!prevIsValid) { dst.moveTo(s[1], s[2]); prevIsValid = true; }
        if (v === V_QUAD) { dst.quadTo(s[3], s[4], s[5], s[6]); lastX = s[5]; lastY = s[6]; }
        else if (v === V_CONIC) { dst.conicTo(s[3], s[4], s[5], s[6], s[7]); lastX = s[5]; lastY = s[6]; }
        else { dst.cubicTo(s[3], s[4], s[5], s[6], s[7], s[8]); lastX = s[7]; lastY = s[8]; }
        fsx = 0; fsy = 0; break;
      }
      case V_CLOSE:
        if (fsx || fsy) dst.quadTo(lastX, lastY, lastX + fsx, lastY + fsy);
        dst.close(); prevIsValid = false; break;
    }
    if (prevVerb === V_MOVE) { fsx = sx; fsy = sy; }
    prevVerb = v;
  }
  if (prevIsValid) dst.lineTo(lastX, lastY); // kDone_Verb
  return dst;
}

/** Signed area of the polygon through the path's points (orientation of a difference clip). */
function signedArea(model) {
  let a = 0; const p = model.pts;
  for (let i = 0; i + 3 < p.length; i += 2) a += p[i] * p[i + 3] - p[i + 2] * p[i + 1];
  return a;
}

// ---------------------------------------------------------------- reader

class Reader {
  constructor(f, i = 0, end = f.length) { this.f = f; this.i = i; this.end = end; }
  get done() { return this.i >= this.end; }
  n() { return this.f[this.i++]; }
  int() { return this.f[this.i++] | 0; }
  text() {
    const len = this.int(), f = this.f;
    let s = '';
    for (let k = 0; k < len; k += 4096) s += String.fromCharCode.apply(null, f.subarray(this.i + k, this.i + Math.min(len, k + 4096)));
    this.i += len;
    return s;
  }
}

// ---------------------------------------------------------------- the painter

const TEXT_STRETCH = [null, 'ultra-condensed', 'extra-condensed', 'condensed', 'semi-condensed', 'normal',
  'semi-expanded', 'expanded', 'extra-expanded', 'ultra-expanded'];

export class Painter {
  constructor(options = {}) {
    this.warned = new Set();
    this.onWarn = options.onWarn ?? (m => console.warn('livecharts painter: ' + m));
    this.onText = options.onText ?? null; // tests: called with each glyph's device box [x0, y0, x1, y1]
    this.layers = [];
    this.opaque = 0; // > 0 while drawing a stroke-and-fill layer: receives the paint's alpha
  }

  warn(m) { if (!this.warned.has(m)) { this.warned.add(m); this.onWarn(m); } }

  /** Paints one frame (Float32Array, buffer v2) on ctx; dpr scales the frame's coordinates to the canvas. */
  paint(ctx, f, dpr = 1) {
    this.ctx = ctx;
    this.dpr = dpr;
    this.res = new Map();       // resource id -> object (per frame)
    this.paths = new Map();     // path id -> { model, fill, p2d, m }
    this.base = [dpr, 0, 0, dpr, 0, 0];
    this.sk = [1, 0, 0, 1, 0, 0]; // Skia's total matrix, in float32 as SkCanvas computes it (SkM44 pre-operations)
    this.m = this.base;           // the device matrix: base (dpr) * sk
    this.stack = [];              // [sk] per save (Skia's save count = stack.length + 1)
    this.gen = 0;               // bumps on restore: the context's state (font) may have changed
    this.font = null; this.fontGen = -1;
    this.width = ctx.canvas.width; this.height = ctx.canvas.height;
    // SkPaint defaults (BufferPainter resets the paint at the start of a frame)
    this.p = { style: FILL, r: 0, g: 0, b: 0, a: 255, width: 0, cap: 0, join: 0, miter: 4, aa: false, blend: 3,
      shader: -1, cf: -1, imf: -1, pe: -1 };
    ctx.save();
    ctx.setTransform(...this.base);
    try { this.run(new Reader(f)); }
    finally {
      for (let k = this.stack.length; k > 0; k--) ctx.restore();
      ctx.restore();
      this.res = this.paths = null;
    }
  }

  run(r) {
    const ctx = this.ctx;
    while (!r.done) {
      const op = r.int();
      switch (op) {
        case OP.Begin: { const v = r.int(); if (v !== 2) throw new Error(`buffer version ${v}, expected 2`); r.i += 2; break; }

        // --- canvas state: SkCanvas save/restore keep matrix and clip (not the paint)
        case OP.Save: ctx.save(); this.stack.push(this.sk); break;
        case OP.Restore: this.restoreTo(this.stack.length); break;                  // no-op at save count 1
        case OP.RestoreToCount: this.restoreTo(Math.max(1, r.int())); break;
        case OP.Translate: { // SkM44::preTranslate: col3 = c0*dx + (c1*dy + c3)
          const dx = r.n(), dy = r.n(), k = this.sk;
          this.setSk([k[0], k[1], k[2], k[3], f32(f32(k[0] * dx) + f32(f32(k[2] * dy) + k[4])), f32(f32(k[1] * dx) + f32(f32(k[3] * dy) + k[5]))]);
          break;
        }
        case OP.Scale: { // SkM44::preScale
          const sx = r.n(), sy = r.n(), k = this.sk;
          this.setSk([f32(k[0] * sx), f32(k[1] * sx), f32(k[2] * sy), f32(k[3] * sy), k[4], k[5]]);
          break;
        }
        case OP.RotateDegrees: { const d = r.n(); this.concat([...rotation(d), 0, 0]); break; }
        case OP.Skew: { const sx = r.n(), sy = r.n(); this.concat([1, sy, sx, 1, 0, 0]); break; } // SkMatrix::setSkew
        case OP.Concat: case OP.SetMatrix: {
          const m = fromSk(r.f, r.i);
          if (r.f[r.i + 6] !== 0 || r.f[r.i + 7] !== 0 || r.f[r.i + 8] !== 1) this.warn('perspective matrix drawn as affine');
          r.i += 9;
          if (op === OP.Concat) this.concat(m);
          else this.setSk(m.map(f32)); // SetMatrix: relative to the DPR base
          break;
        }
        case OP.ClipRect: { const l = r.n(), t = r.n(), rr = r.n(), b = r.n(), cop = r.int(), aa = r.int(); this.clipRect(l, t, rr, b, cop, aa); break; }
        case OP.ClipPath: { const id = r.int(), cop = r.int(); r.i++; this.clipPath(id, cop); break; }
        case OP.Clear: { const c = [r.n(), r.n(), r.n(), r.n()]; this.clear(c); break; }

        // --- paint state: the whole SkPaint of the next draws
        case OP.Paint: {
          const p = this.p;
          p.style = r.int(); p.r = r.int(); p.g = r.int(); p.b = r.int(); p.a = r.int();
          p.width = r.n(); p.cap = r.int(); p.join = r.int(); p.miter = r.n(); p.aa = r.int() !== 0;
          p.blend = r.int(); p.shader = r.int(); p.cf = r.int(); p.imf = r.int(); p.pe = r.int(); r.i++; // dither: ignored
          break;
        }

        // --- resources
        case OP.LinearGradient: case OP.RadialGradient: {
          const id = r.int();
          const g = op === OP.LinearGradient
            ? { kind: 'linear', x0: r.n(), y0: r.n(), x1: r.n(), y1: r.n() }
            : { kind: 'radial', x0: r.n(), y0: r.n(), radius: r.n() };
          g.tile = r.int();
          const n = r.int();
          g.colors = [];
          for (let k = 0; k < n; k++) g.colors.push([r.n(), r.n(), r.n(), r.n()]);
          g.pos = null;
          if (r.int()) { g.pos = []; for (let k = 0; k < n; k++) g.pos.push(r.n()); }
          this.res.set(id, g);
          break;
        }
        case OP.BlendColorFilter: { const id = r.int(); this.res.set(id, { kind: 'blend', color: [r.n(), r.n(), r.n(), r.n()], mode: r.int() }); break; }
        case OP.DropShadowFilter: case OP.DropShadowOnlyFilter: {
          const id = r.int();
          this.res.set(id, { kind: 'shadow', only: op === OP.DropShadowOnlyFilter, dx: r.n(), dy: r.n(), sx: r.n(), sy: r.n(),
            color: [r.n(), r.n(), r.n(), r.n()], input: r.int() });
          break;
        }
        case OP.BlurFilter: { const id = r.int(); this.res.set(id, { kind: 'blur', sx: r.n(), sy: r.n(), input: r.int() }); break; }
        case OP.MergeFilter: { const id = r.int(), n = r.int(); const inputs = []; for (let k = 0; k < n; k++) inputs.push(r.int()); this.res.set(id, { kind: 'merge', inputs }); break; }
        case OP.DashEffect: {
          const id = r.int(), n = r.int(); const iv = []; for (let k = 0; k < n; k++) iv.push(r.n());
          const phase = r.n();
          // SkDashPathEffect::Make: null (no effect) for an odd count, a negative interval or a zero length
          const ok = n >= 2 && n % 2 === 0 && iv.every(x => x >= 0) && iv.reduce((a, b) => a + b, 0) > 0;
          this.res.set(id, ok ? { kind: 'dash', intervals: iv, phase } : null);
          break;
        }
        case OP.CornerEffect: { const id = r.int(); const radius = r.n(); this.res.set(id, radius > 0 ? { kind: 'corner', radius } : null); break; }
        case OP.Typeface: {
          const id = r.int(); r.i += 5; r.text(); // origin, requested weight/width/slant/codepoint, requested name
          const weight = r.int(), width = r.int(), slant = r.int();
          const family = r.text();
          this.res.set(id, { family, weight, width, slant });
          break;
        }
        case OP.Font: {
          const id = r.int(), tf = this.res.get(r.int()) ?? { family: '', weight: 400, width: 5, slant: 0 };
          const size = r.n(), scaleX = r.n(), skewX = r.n(); r.i += 2; const flags = r.int(); // edging, hinting
          // the CSS font the engine measured the text with (text.js), so layout and drawing agree
          const css = tf.family ? cssFont(tf.family, tf.weight, tf.slant, size) : `${tf.weight} ${size}px sans-serif`;
          this.res.set(id, { css, stretch: TEXT_STRETCH[tf.width] ?? 'normal',
            size, scaleX, skewX, flags });
          break;
        }
        case OP.Path: {
          const id = r.int(), fill = r.int(), count = r.int();
          const model = this.readPath(r.f, r.i, r.i + count);
          r.i += count;
          this.paths.set(id, { model, fill, p2d: null, m: null, corner: null });
          break;
        }

        // --- draws, with the current paint
        case OP.DrawRect: { const l = r.n(), t = r.n(), rr = r.n(), b = r.n(); this.drawRect(l, t, rr, b); break; }
        case OP.DrawRoundRect: {
          const l = r.n(), t = r.n(), rr = r.n(), b = r.n(), rx = r.n(), ry = r.n();
          // SkCanvas::drawRoundRect -> SkRRect::setRectXY: a rect when a radius is <= 0, an oval when they fill it
          const q = rrect(l, t, rr, b, rx, ry);
          if (q.type === 'rect' || (q.type === 'empty')) { this.drawRect(l, t, rr, b); break; }
          const model = new SkPathModel();
          if (q.type === 'oval') model.addOval(q.l, q.t, q.r, q.b, 0, 1); else model.addRoundRect(q.l, q.t, q.r, q.b, q.rx, q.ry, 0);
          this.drawModel(model, 0);
          break;
        }
        case OP.DrawOval: case OP.DrawCircle: {
          let l, t, rr, b;
          if (op === OP.DrawOval) { l = r.n(); t = r.n(); rr = r.n(); b = r.n(); }
          else { const cx = r.n(), cy = r.n(), rad = Math.max(0, r.n()); l = f32(cx - rad); t = f32(cy - rad); rr = f32(cx + rad); b = f32(cy + rad); }
          // SkCanvas::drawOval sorts the rect; the raster device draws the path of SkPath::addOval
          const model = new SkPathModel();
          model.addOval(Math.min(l, rr), Math.min(t, b), Math.max(l, rr), Math.max(t, b), 0, 1);
          this.drawModel(model, 0);
          break;
        }
        case OP.DrawLine: {
          // SkCanvas::drawLine = drawPoints(kLines): always stroked, whatever the paint style
          const model = new SkPathModel();
          model.moveTo(r.n(), r.n()); model.lineTo(r.n(), r.n());
          this.drawModel(model, 0, STROKE);
          break;
        }
        case OP.DrawPoints: { const mode = r.int(), n = r.int(); const pts = r.f.subarray(r.i, r.i + 2 * n); r.i += 2 * n; this.drawPoints(mode, pts); break; }
        case OP.DrawPath: { const e = this.paths.get(r.int()); if (e) this.drawEntry(e); break; }
        case OP.DrawPaint: this.drawPaint(); break;
        case OP.DrawTextBlob: {
          const x = r.n(), y = r.n(), font = this.res.get(r.int()), n = r.int();
          r.i += n;                              // glyph ids: a browser draws the characters of the source text
          const pos = r.f.subarray(r.i, r.i + 2 * n); r.i += 2 * n;
          const text = r.text();
          if (font && n) this.drawText(font, text, x, y, pos, false);
          break;
        }
        case OP.DrawText: {
          const x = r.n(), y = r.n(), font = this.res.get(r.int()), text = r.text();
          if (font && text) this.drawText(font, text, x, y, null, true);
          break;
        }
        default: throw new Error(`livecharts painter: unknown op ${op} at ${r.i - 1}`);
      }
    }
  }

  // ------------------------------------------------------------ state

  /** SkM44::preConcat of an affine matrix, in float32 (column j = c0*b0j + (c1*b1j + c3*b3j)). */
  concat(n) {
    const k = this.sk;
    this.setSk([
      f32(f32(k[0] * n[0]) + f32(k[2] * n[1])), f32(f32(k[1] * n[0]) + f32(k[3] * n[1])),
      f32(f32(k[0] * n[2]) + f32(k[2] * n[3])), f32(f32(k[1] * n[2]) + f32(k[3] * n[3])),
      f32(f32(k[0] * n[4]) + f32(f32(k[2] * n[5]) + k[4])), f32(f32(k[1] * n[4]) + f32(f32(k[3] * n[5]) + k[5])),
    ]);
  }

  setSk(k) {
    this.sk = k;
    this.m = this.dpr === 1 ? k : mul(this.base, k);
    this.ctx.setTransform(...this.m);
  }

  restoreTo(count) { // SkCanvas::restoreToCount: pops saves until the save count is `count`
    let k = this.sk;
    while (this.stack.length >= count && this.stack.length > 0) { k = this.stack.pop(); this.ctx.restore(); }
    this.setSk(k);
    this.gen++;
  }

  /** SkCanvas::clipRect: intersect or difference; a non-antialiased clip snaps to whole device pixels. */
  clipRect(l, t, r, b, op, aa) {
    const ctx = this.ctx, m = this.m;
    const p = new Path2D();
    if (!aa && axisAligned(m)) {
      // SkRasterClip (BW): the device rect rounded (SkRect::round)
      const x0 = Math.floor(mapX(m, l, t) + 0.5), y0 = Math.floor(mapY(m, l, t) + 0.5);
      const x1 = Math.floor(mapX(m, r, b) + 0.5), y1 = Math.floor(mapY(m, r, b) + 0.5);
      ctx.setTransform(1, 0, 0, 1, 0, 0);
      if (op === 0) p.rect(-1, -1, this.width + 2, this.height + 2); // difference: the outside, even-odd
      p.rect(Math.min(x0, x1), Math.min(y0, y1), Math.abs(x1 - x0), Math.abs(y1 - y0));
      ctx.clip(p, 'evenodd');
      ctx.setTransform(...m);
      return;
    }
    if (op === 0) this.outsideRect(p);
    p.rect(Math.min(l, r), Math.min(t, b), Math.abs(r - l), Math.abs(b - t));
    ctx.clip(p, 'evenodd');
  }

  /** A rect covering the whole canvas in local coordinates (for difference clips and DrawPaint). */
  outsideRect(p, dir = 1) {
    const inv = invert(this.m);
    if (!inv) return;
    const W = this.width + 2, H = this.height + 2;
    const c = dir > 0 ? [-1, -1, W, -1, W, H, -1, H] : [-1, -1, -1, H, W, H, W, -1];
    p.moveTo(mapX(inv, c[0], c[1]), mapY(inv, c[0], c[1]));
    for (let k = 2; k < 8; k += 2) p.lineTo(mapX(inv, c[k], c[k + 1]), mapY(inv, c[k], c[k + 1]));
    p.closePath();
  }

  /** SkCanvas::clipPath: intersect with the path's fill; difference = the outside of it. */
  clipPath(id, op) {
    const e = this.paths.get(id);
    if (!e) return;
    const ctx = this.ctx;
    const evenOdd = e.fill === 1 || e.fill === 3, inverse = e.fill >= 2;
    const inside = op === 1 ? !inverse : inverse; // clip to the inside of the fill, or to its outside
    if (inside) { ctx.clip(this.path2d(e)[0], evenOdd ? 'evenodd' : 'nonzero'); return; }
    // outside of the fill: even-odd with a covering rect is exact for even-odd fills; for nonzero fills the
    // covering rect winds against the path (exact unless contours overlap with the same orientation)
    const p = new Path2D();
    if (evenOdd) { this.outsideRect(p); p.addPath(this.path2d(e)[0]); ctx.clip(p, 'evenodd'); return; }
    this.outsideRect(p, signedArea(e.model) > 0 ? -1 : 1);
    p.addPath(this.path2d(e)[0]);
    ctx.clip(p, 'nonzero');
  }

  /** SkCanvas::clear = drawColor(color, kSrc): replaces every pixel inside the clip, ignoring the matrix. */
  clear(c) {
    const ctx = this.ctx;
    ctx.save();
    ctx.setTransform(1, 0, 0, 1, 0, 0);
    ctx.globalCompositeOperation = 'copy';
    ctx.globalAlpha = 1;
    ctx.fillStyle = css(c[0], c[1], c[2], c[3]);
    ctx.fillRect(0, 0, this.width, this.height);
    ctx.restore();
    this.gen++;
  }

  // ------------------------------------------------------------ paths

  readPath(f, i, end) {
    const r = new Reader(f, i, end);
    let p = new SkPathModel();
    let first = true;
    while (!r.done) {
      const v = r.int();
      switch (v) {
        case PV.MoveTo: p.moveTo(r.n(), r.n()); break;
        case PV.LineTo: p.lineTo(r.n(), r.n()); break;
        case PV.QuadTo: p.quadTo(r.n(), r.n(), r.n(), r.n()); break;
        case PV.ConicTo: p.conicTo(r.n(), r.n(), r.n(), r.n(), r.n()); break;
        case PV.CubicTo: p.cubicTo(r.n(), r.n(), r.n(), r.n(), r.n(), r.n()); break;
        case PV.Close: p.close(); break;
        case PV.RMoveTo: p.rMoveTo(r.n(), r.n()); break;
        case PV.RLineTo: p.rLineTo(r.n(), r.n()); break;
        case PV.RQuadTo: p.rQuadTo(r.n(), r.n(), r.n(), r.n()); break;
        case PV.RCubicTo: p.rCubicTo(r.n(), r.n(), r.n(), r.n(), r.n(), r.n()); break;
        case PV.ArcToOval: p.arcToOval(r.n(), r.n(), r.n(), r.n(), r.n(), r.n(), r.n() !== 0); break;
        case PV.ArcToTangent: p.arcToTangent(r.n(), r.n(), r.n(), r.n(), r.n()); break;
        case PV.ArcToSvg: p.arcToSvg(r.n(), r.n(), r.n(), r.int(), r.int(), r.n(), r.n()); break;
        case PV.AddCircle: p.addCircle(r.n(), r.n(), r.n(), r.int()); break;
        case PV.AddRect: { const l = r.n(), t = r.n(), rr = r.n(), b = r.n(); p.addRect(l, t, rr, b, r.int()); break; }
        case PV.AddOval: { const l = r.n(), t = r.n(), rr = r.n(), b = r.n(); p.addOval(l, t, rr, b, r.int(), 1); break; }
        case PV.AddRoundRect: { const l = r.n(), t = r.n(), rr = r.n(), b = r.n(), rx = r.n(), ry = r.n(); p.addRoundRect(l, t, rr, b, rx, ry, r.int()); break; }
        case PV.AddArc: p.addArc(r.n(), r.n(), r.n(), r.n(), r.n(), r.n()); break;
        case PV.Reset: p.reset(); break;
        case PV.Svg: {
          const parsed = parseSvg(r.text());
          if (!parsed) { this.warn('invalid SVG path data'); break; }
          if (first && r.done) p = parsed; else p.addPath(parsed);
          break;
        }
        default: throw new Error(`lvc-painter2: unknown path verb ${v}`);
      }
      first = false;
    }
    return p;
  }

  /**
   * The entry's Path2D for the current matrix: [fill, stroke] (the same object without conics; rebuilt only
   * when conics need another subdivision).
   */
  path2d(e) {
    const m = this.m, model = e.model;
    if (e.p2d && (!model.hasConics || (e.m[0] === m[0] && e.m[1] === m[1] && e.m[2] === m[2] && e.m[3] === m[3]))) return e.p2d;
    const fill = toPath2D(model, m, false);
    e.p2d = model.hasConics ? [fill, toPath2D(model, m, true)] : [fill, fill];
    e.m = m;
    return e.p2d;
  }

  drawEntry(e, style) {
    const pe = this.p.pe >= 0 ? this.res.get(this.p.pe) : null;
    let p2d;
    if (pe && pe.kind === 'corner') {
      // the corner effect makes a new path (cached per radius)
      if (!e.corner || e.corner.radius !== pe.radius) e.corner = { radius: pe.radius, model: cornerPath(e.model, pe.radius), p2d: null, m: null };
      p2d = this.path2d(e.corner);
    } else p2d = this.path2d(e);
    this.drawShape({ kind: 'path', p2d: p2d[0], p2dStroke: p2d[1], model: e.model, rule: e.fill === 1 || e.fill === 3 ? 'evenodd' : 'nonzero', inverse: e.fill >= 2 }, style);
  }

  drawModel(model, fill, style) { this.drawEntry({ model, fill, p2d: null, m: null, corner: null }, style); }

  drawRect(l, t, r, b) {
    const p = this.p;
    if (!p.aa && p.style === FILL && axisAligned(this.m) && p.pe < 0) {
      // SkScan::FillRect (non-AA): the device rect rounded to whole pixels
      const m = this.m, inv = invert(m);
      const x0 = Math.floor(mapX(m, Math.min(l, r), 0) + 0.5), x1 = Math.floor(mapX(m, Math.max(l, r), 0) + 0.5);
      const y0 = Math.floor(mapY(m, 0, Math.min(t, b)) + 0.5), y1 = Math.floor(mapY(m, 0, Math.max(t, b)) + 0.5);
      if (inv) {
        const lx0 = mapX(inv, x0, y0), ly0 = mapY(inv, x0, y0), lx1 = mapX(inv, x1, y1), ly1 = mapY(inv, x1, y1);
        this.drawShape({ kind: 'rect', l: Math.min(lx0, lx1), t: Math.min(ly0, ly1), r: Math.max(lx0, lx1), b: Math.max(ly0, ly1) });
      }
      return;
    }
    // SkCanvas::drawRect sorts the rect
    this.drawShape({ kind: 'rect', l: Math.min(l, r), t: Math.min(t, b), r: Math.max(l, r), b: Math.max(t, b) });
  }

  /** SkCanvas::drawPoints: points (squares, or circles with a round cap), lines (pairs), polygon. Always stroked. */
  drawPoints(mode, pts) {
    const n = pts.length >> 1, model = new SkPathModel();
    if (mode === 0) {
      const w = this.p.width > 0 ? this.p.width : 1 / this.scale(), h = w / 2;
      for (let k = 0; k < n; k++) {
        const x = pts[2 * k], y = pts[2 * k + 1];
        if (this.p.cap === 1) model.addCircle(x, y, h, 0); else model.addRect(x - h, y - h, x + h, y + h, 0);
      }
      const style = this.p.style;
      this.p.style = FILL;
      try { this.drawModel(model, 0); } finally { this.p.style = style; }
      return;
    }
    if (mode === 1) for (let k = 0; k + 1 < n; k += 2) { model.moveTo(pts[4 * (k >> 1)], pts[4 * (k >> 1) + 1]); model.lineTo(pts[4 * (k >> 1) + 2], pts[4 * (k >> 1) + 3]); }
    else for (let k = 0; k < n; k++) (k ? model.lineTo : model.moveTo).call(model, pts[2 * k], pts[2 * k + 1]);
    this.drawModel(model, 0, STROKE);
  }

  /** SkCanvas::drawPaint: fills the whole clip with the paint. */
  drawPaint() {
    const p2d = new Path2D();
    this.outsideRect(p2d);
    this.drawShape({ kind: 'path', p2d, rule: 'nonzero', inverse: false }, FILL);
  }

  /** Uniform scale of the current matrix (device pixels per local unit). */
  scale() { const m = this.m; return Math.sqrt(Math.abs(m[0] * m[3] - m[1] * m[2])) || 1; }

  // ------------------------------------------------------------ text

  /**
   * DrawTextBlob: each glyph's character at its recorded position (positions come from HarfBuzz with the
   * recorder's fonts). Without subpixel positioning Skia rounds each glyph origin to a whole device pixel;
   * with it, x snaps to 1/4 pixel. When glyphs and characters do not map one to one (ligatures, clusters),
   * the run's text is drawn as one string at the first glyph's position.
   * DrawText (SKTextBlob.Create): the string laid out by the font's advances (no kerning).
   */
  textOps(font, text, x, y, pos, legacy) {
    const chars = pos ? clusters(text, pos.length / 2) : null;
    const perGlyph = !!chars;
    // SkGlyphPositionRoundingSpec: device positions rounded to whole pixels, or x to 1/4 pixel with subpixel
    // positioning on an axis-aligned matrix (with rotation Skia rounds both axes to whole pixels)
    const m = this.m, aligned = axisAligned(m), inv = invert(m);
    const subpixel = (font.flags & F_SUBPIXEL) !== 0 && aligned;
    // float32 math as Skia's (origin + glyph position, SkMatrix affine map, + rounding bias, floor): positions
    // that land on .5 under a rotation with -4e-8 terms round as in Skia
    // (SkDrawableGlyphBuffer::startDevice: matrix.preTranslate(origin), postTranslate(half sample frequency),
    // mapPoints, floor)
    const [ma, mb, mc, md] = m.map(f32);
    const hx = subpixel ? 0.125 : 0.5;
    const me = f32(f32(f32(m[4]) + f32(f32(ma * x) + f32(mc * y))) + hx);
    const mf = f32(f32(f32(m[5]) + f32(f32(mb * x) + f32(md * y))) + 0.5);
    const place = (px, py) => {
      if (!inv) return [x + px, y + py];
      const lx = f32(px), ly = f32(py);
      let dx = f32(f32(f32(lx * ma) + f32(ly * mc)) + me), dy = f32(f32(f32(lx * mb) + f32(ly * md)) + mf);
      dx = subpixel ? Math.floor(dx * 4) / 4 : Math.floor(dx);
      dy = Math.floor(dy);
      return [mapX(inv, dx, dy), mapY(inv, dx, dy)];
    };
    const items = [];
    if (perGlyph) {
      for (let k = 0; k < chars.length; k++) {
        if (chars[k] === ' ' || chars[k] === ' ') continue;
        items.push([chars[k], ...place(pos[2 * k], pos[2 * k + 1])]);
      }
    } else {
      items.push([text, ...place(pos ? pos[0] : 0, pos ? pos[1] : 0)]);
    }
    return { items, kerning: legacy || perGlyph ? 'none' : 'normal' };
  }

  drawText(font, text, x, y, pos, legacy) {
    const ops = this.textOps(font, text, x, y, pos, legacy);
    if (this.onText) {
      const m = this.m, sz = font.size;
      for (const [str, px, py] of ops.items) {
        const w = sz * (str.length > 1 ? 0.75 * str.length : 1.1) * Math.max(1, font.scaleX);
        const cs = [[px - 0.3 * sz, py - 1.1 * sz], [px + w, py - 1.1 * sz], [px - 0.3 * sz, py + 0.4 * sz], [px + w, py + 0.4 * sz]]
          .map(([cx, cy]) => [mapX(m, cx, cy), mapY(m, cx, cy)]);
        this.onText([Math.min(...cs.map(c => c[0])), Math.min(...cs.map(c => c[1])), Math.max(...cs.map(c => c[0])), Math.max(...cs.map(c => c[1]))]);
      }
    }
    this.drawShape({ kind: 'text', font, ops });
  }

  setFont(c, font, kerning) {
    if (c !== this.ctx || this.font !== font || this.fontGen !== this.gen) {
      c.font = font.css;
      c.fontStretch = font.stretch;
      if (c === this.ctx) { this.font = font; this.fontGen = this.gen; }
    }
    c.fontKerning = kerning;
  }

  /** Fills or strokes a text shape; embolden = Skia's fake bold (outline stroked and filled, width from size). */
  paintText(c, sh, mode) {
    const { font, ops } = sh;
    this.setFont(c, font, ops.kerning);
    const transformed = font.scaleX !== 1 || font.skewX !== 0;
    let extra = 0;
    if (font.flags & F_EMBOLDEN) {
      // SkScalerContext: kStdFakeBoldInterpKeys {9, 36} -> {1/24, 1/32} of the size
      const s = font.size, k = s <= 9 ? 1 / 24 : s >= 36 ? 1 / 32 : 1 / 24 + (s - 9) / 27 * (1 / 32 - 1 / 24);
      extra = s * k * 0.5; // Skia on macOS renders emboldened glyphs from paths; half the generic width matches its ink best
    }
    for (const [str, px, py] of ops.items) {
      if (transformed) { c.save(); c.translate(px, py); c.transform(font.scaleX, 0, font.skewX, 1, 0, 0); }
      const ox = transformed ? 0 : px, oy = transformed ? 0 : py;
      if (mode === 'fill') {
        c.fillText(str, ox, oy);
        if (extra) {
          const lw = c.lineWidth, ss = c.strokeStyle, lj = c.lineJoin;
          c.lineWidth = extra; c.strokeStyle = c.fillStyle; c.lineJoin = 'miter';
          c.strokeText(str, ox, oy);
          c.lineWidth = lw; c.strokeStyle = ss; c.lineJoin = lj;
        }
      } else c.strokeText(str, ox, oy);
      if (transformed) c.restore();
    }
  }

  // ------------------------------------------------------------ shading

  /** The paint's alpha factor and style for fills/strokes on context c (Skia's shader * paint alpha * color filter). */
  applyPaint(c, stroke) {
    const p = this.p;
    let alpha = 1, style;
    const cf = p.cf >= 0 ? this.res.get(p.cf) : null;
    const shader = p.shader >= 0 ? this.res.get(p.shader) : null;
    const sh = shader ? this.shaderStyle(c, shader) : null;
    if (sh && sh.style) {
      style = sh.style;
      alpha = p.a / 255; // the paint's alpha modulates the shader
      if (cf) alpha *= this.filterAlpha(cf);
    } else {
      // solid color (or a degenerate gradient's color, modulated by the paint alpha)
      let r = p.r, g = p.g, b = p.b, a = p.a;
      if (sh) { [r, g, b] = sh.color; a = Math.round(sh.color[3] * p.a / 255); }
      if (cf) [r, g, b, a] = this.filterColor(cf, [r, g, b, a]);
      if (this.opaque) { this.opaque = a / 255; a = 255; } // stroke-and-fill layer: alpha applied afterwards
      style = css(r, g, b, a);
    }
    if (this.opaque && alpha < 1) { this.opaque = alpha; alpha = 1; }
    if (stroke) {
      c.strokeStyle = style;
      // width 0 = hairline: one device pixel, whatever the matrix
      c.lineWidth = p.width > 0 ? p.width : 1 / this.scale();
      c.lineCap = p.cap === 1 ? 'round' : p.cap === 2 ? 'square' : 'butt';
      // SkStroke: a miter limit <= 1 makes miter joins bevels (canvas ignores miterLimit <= 0, and SkiaSharpView
      // paints use StrokeMiter = 0); a limit below sqrt(2) also sends stroked rects through the path stroker,
      // which the same settings do in Chrome's Skia
      c.lineJoin = p.join === 1 ? 'round' : p.join === 2 || p.miter <= 1 ? 'bevel' : 'miter';
      if (p.miter > 1) c.miterLimit = p.miter;
      const pe = p.pe >= 0 ? this.res.get(p.pe) : null;
      if (pe && pe.kind === 'dash') { c.setLineDash(pe.intervals); c.lineDashOffset = pe.phase; } else c.setLineDash([]);
    } else c.fillStyle = style;
    c.globalAlpha = alpha;
  }

  /** SkColorFilters::Blend(color, mode) on a solid color: the blend of the filter color over it. */
  filterColor(cf, c) {
    if (cf.kind !== 'blend') return c;
    const s = [cf.color[0] / 255, cf.color[1] / 255, cf.color[2] / 255].map(v => v * cf.color[3] / 255).concat(cf.color[3] / 255);
    const d = [c[0] / 255, c[1] / 255, c[2] / 255].map(v => v * c[3] / 255).concat(c[3] / 255);
    const o = blendPremul(cf.mode, s, d);
    const a = Math.max(0, Math.min(1, o[3]));
    if (a === 0) return [0, 0, 0, 0];
    return [0, 1, 2].map(i => Math.round(Math.max(0, Math.min(1, o[i] / a)) * 255)).concat(Math.round(a * 255));
  }

  /** The blend color filter on a shader, as an alpha factor (DstIn: SkiaSharpView's opacity masks). */
  filterAlpha(cf) {
    const ca = cf.color[3] / 255;
    switch (cf.mode) {
      case 2: return 1;            // Dst
      case 6: return ca;           // DstIn
      case 8: return 1 - ca;       // DstOut
      case 3: if (ca === 0) return 1; break;
      default: break;
    }
    this.warn(`blend color filter mode ${cf.mode} on a gradient approximated`);
    return 1;
  }

  /**
   * A CanvasGradient for a Skia gradient shader in the current local coordinates, or { color } for the
   * degenerate cases (one stop: SkShaders::Color; start == end or radius 0: SkGradientShader's
   * MakeDegenerateGradient), or { style: null, color: transparent } for an empty decal.
   */
  shaderStyle(c, g) {
    const n = g.colors.length;
    if (n === 0) return null;
    if (n === 1) return { color: g.colors[0] };
    const degenerate = g.kind === 'linear'
      ? Math.hypot(g.x1 - g.x0, g.y1 - g.y0) <= 1 / 32768
      : g.radius <= 1 / 32768;
    if (g.kind === 'radial' && g.radius < 0) return null; // SkGradientShader::MakeRadial returns null: plain color
    if (degenerate) {
      if (g.tile === 3) return { color: [0, 0, 0, 0] };              // decal: nothing
      if (g.tile === 0) return { color: g.colors[n - 1] };           // clamp: the last color
      const avg = [0, 1, 2, 3].map(i => g.colors.reduce((s, col) => s + col[i], 0) / n); // repeat/mirror: average
      return { color: avg };
    }
    // stop positions: SkGradientShaderBase pins each position into [previous, 1]
    const pos = [];
    for (let k = 0; k < n; k++) {
      const raw = g.pos ? g.pos[k] : k / (n - 1);
      pos.push(Math.min(1, Math.max(k ? pos[k - 1] : 0, raw)));
    }
    const stops = unpremulStops(g.colors, pos);
    // tile modes other than clamp: repeat the stops over the t range the canvas can show
    let t0 = 0, t1 = 1;
    if (g.tile !== 0) [t0, t1] = this.tRange(g);
    let grad;
    if (g.kind === 'linear') {
      const dx = g.x1 - g.x0, dy = g.y1 - g.y0;
      grad = c.createLinearGradient(g.x0 + dx * t0, g.y0 + dy * t0, g.x0 + dx * t1, g.y0 + dy * t1);
    } else {
      grad = c.createRadialGradient(g.x0, g.y0, 0, g.x0, g.y0, g.radius * t1);
    }
    const span = t1 - t0;
    for (let k = t0; k < t1; k++) {
      const mirror = g.tile === 2 && ((k % 2) + 2) % 2 === 1;
      for (const [o, col] of stops) {
        let off = mirror ? 1 - o : o;
        let cc = col;
        if (g.tile === 3 && k !== 0) cc = 'rgba(0,0,0,0)';
        grad.addColorStop(Math.min(1, Math.max(0, (k + off - t0) / span)), cc);
      }
      if (mirror) { /* stops were added in reverse order of offsets: canvas sorts them by offset */ }
    }
    return { style: grad };
  }

  /** The integer t range [t0, t1) of a repeating gradient that covers the canvas (at most 256 periods). */
  tRange(g) {
    const inv = invert(this.m);
    if (!inv) return [0, 1];
    const W = this.width, H = this.height;
    const corners = [[0, 0], [W, 0], [0, H], [W, H]].map(([x, y]) => [mapX(inv, x, y), mapY(inv, x, y)]);
    let lo = Infinity, hi = -Infinity;
    for (const [x, y] of corners) {
      let t;
      if (g.kind === 'linear') {
        const dx = g.x1 - g.x0, dy = g.y1 - g.y0;
        t = ((x - g.x0) * dx + (y - g.y0) * dy) / (dx * dx + dy * dy);
      } else t = Math.hypot(x - g.x0, y - g.y0) / g.radius;
      lo = Math.min(lo, t); hi = Math.max(hi, t);
    }
    if (g.tile === 3) { lo = Math.min(lo, -1); hi = Math.max(hi, 2); } // decal: transparent periods around [0, 1]
    if (g.kind === 'radial') lo = 0;                                     // radial t starts at the center
    let t0 = Math.floor(lo), t1 = Math.max(t0 + 1, Math.ceil(hi));
    if (t1 - t0 > 256) { t0 = Math.max(t0, -128); t1 = Math.min(t1, t0 + 256); }
    return [t0, t1];
  }

  // ------------------------------------------------------------ drawing a shape with the paint

  /** Fills/strokes the shape on context c with the current paint (no image filter, c's composite op). */
  paintShape(c, sh, style) {
    const fill = () => {
      this.applyPaint(c, false);
      if (sh.kind === 'rect') c.fillRect(sh.l, sh.t, sh.r - sh.l, sh.b - sh.t);
      else if (sh.kind === 'path') c.fill(sh.p2d, sh.rule);
      else this.paintText(c, sh, 'fill');
    };
    const stroke = () => {
      this.applyPaint(c, true);
      if (sh.kind === 'rect') c.strokeRect(sh.l, sh.t, sh.r - sh.l, sh.b - sh.t);
      else if (sh.kind === 'path') c.stroke(sh.p2dStroke ?? sh.p2d);
      else this.paintText(c, sh, 'stroke');
    };
    if (style === FILL) fill();
    else if (style === STROKE) stroke();
    else { fill(); stroke(); }
  }

  /**
   * One draw with Skia's paint semantics: image filter (drawn in a layer, or canvas shadows for a plain drop
   * shadow), blend mode limited to the draw's coverage, inverse fill types, stroke-and-fill drawn once.
   */
  drawShape(sh, styleOverride) {
    const p = this.p, ctx = this.ctx;
    const style = styleOverride ?? p.style;
    if (p.blend === 2) return; // Dst: nothing changes
    const imf = p.imf >= 0 ? this.res.get(p.imf) : null;
    const inverse = sh.kind === 'path' && sh.inverse;

    if (CANVAS_SHADOWS && imf && imf.kind === 'shadow' && imf.input < 0 && !imf.only && p.blend === 3 && style !== STROKE_AND_FILL && !inverse) {
      // drop shadow of the draw itself with canvas shadows (offset and blur are in device pixels, so map them as
      // SkDropShadowImageFilter maps them through the CTM; canvas blur = 2 sigma). Faster than the layer, but
      // Chrome's shadow blur is not Skia's blur image filter (the layer's ctx.filter blur is, pixel for pixel)
      const m = this.m;
      ctx.shadowOffsetX = m[0] * imf.dx + m[2] * imf.dy;
      ctx.shadowOffsetY = m[1] * imf.dx + m[3] * imf.dy;
      ctx.shadowBlur = 2 * this.deviceSigma(imf.sx, imf.sy);
      ctx.shadowColor = css(imf.color[0], imf.color[1], imf.color[2], imf.color[3]);
      ctx.globalCompositeOperation = 'source-over';
      this.paintShape(ctx, sh, style);
      ctx.shadowColor = 'rgba(0,0,0,0)'; ctx.shadowBlur = 0; ctx.shadowOffsetX = 0; ctx.shadowOffsetY = 0;
      return;
    }

    const direct = !imf && !inverse && p.blend > 1 && !UNBOUNDED.has(p.blend);
    if (direct && style !== STROKE_AND_FILL) {
      ctx.globalCompositeOperation = COMPOSITE[p.blend];
      this.paintShape(ctx, sh, style);
      ctx.globalCompositeOperation = 'source-over';
      return;
    }
    if (direct && this.opaqueStrokeAndFill()) {
      // stroke-and-fill is one geometry in Skia (the union); with an opaque paint fill + stroke is the same
      ctx.globalCompositeOperation = COMPOSITE[p.blend];
      this.paintShape(ctx, sh, style);
      ctx.globalCompositeOperation = 'source-over';
      return;
    }

    // the general case, as Skia does it for image filters (AutoLayerForImageFilter): the draw goes into a
    // layer (src-over), the image filter runs on the layer, the layer is composited with the blend mode;
    // blend modes are applied only where the draw has coverage
    const shape = inverse ? { kind: 'path', p2d: new Path2D(), rule: 'nonzero' } : sh;
    // the layers only work on the device bounds of the draw, grown by what the filter adds
    this.lb = inverse ? this.canvasBounds() : this.deviceBounds(sh, style, imf);
    if (!this.lb) return;
    const layer = this.layer(0);
    const lc = layer.getContext('2d');
    lc.setTransform(...this.layerMatrix());
    if (inverse) {
      // inverse fill types: the whole canvas filled with the paint, minus the path's fill (any fill rule)
      this.outsideRect(shape.p2d);
      this.paintShape(lc, shape, FILL);
      lc.globalAlpha = 1;
      lc.globalCompositeOperation = 'destination-out';
      lc.fillStyle = '#000';
      lc.fill(sh.p2d, sh.rule);
      lc.globalCompositeOperation = 'source-over';
    } else if (style === STROKE_AND_FILL) {
      // drawn opaque, then the paint's alpha applied once to the union
      this.opaque = 1;
      this.paintShape(lc, shape, style);
      const alpha = this.opaque;
      this.opaque = 0;
      if (alpha < 1) {
        lc.setTransform(1, 0, 0, 1, 0, 0);
        lc.globalAlpha = 1;
        lc.globalCompositeOperation = 'destination-in';
        lc.fillStyle = `rgba(0,0,0,${alpha})`;
        lc.fillRect(0, 0, this.lb.w, this.lb.h);
        lc.globalCompositeOperation = 'source-over';
      }
    } else this.paintShape(lc, shape, style);
    lc.setTransform(1, 0, 0, 1, 0, 0);
    lc.globalAlpha = 1;
    this.nextLayer = 30; // filter results get their own layers (a merge keeps several alive)
    const img = imf ? this.applyFilter(imf, layer, 1) : layer;
    let cov = null;
    if (p.blend <= 1 || UNBOUNDED.has(p.blend)) {
      // coverage: the geometry drawn opaque (with a filter, Skia's layer covers its whole bounds: the alpha of
      // the filtered image is the closest canvas equivalent)
      cov = imf || inverse ? this.alphaMask(img) : this.geometryCoverage(shape, style);
    }
    this.composite(img, p.blend, cov);
  }

  /** True when the paint draws opaque colors (stroke-and-fill can then be fill + stroke). */
  opaqueStrokeAndFill() {
    const p = this.p;
    if (p.a < 255 || p.cf >= 0) return false;
    if (p.shader < 0) return true;
    const g = this.res.get(p.shader);
    return !g || g.colors.every(c => c[3] === 255);
  }

  /** Device sigma of a Skia filter sigma (SkImageFilter maps it through the CTM's scale). */
  deviceSigma(sx, sy, quiet = false) {
    const m = this.m;
    const dx = Math.abs(Math.hypot(m[0], m[1]) * sx), dy = Math.abs(Math.hypot(m[2], m[3]) * sy);
    if (dx !== dy && !quiet) this.warn('anisotropic blur drawn with the average sigma');
    return (dx + dy) / 2;
  }

  /**
   * An offscreen canvas for the layered draws, cleared over the working rect. Layers live in "layer space":
   * pixel (0, 0) is device pixel (lb.x, lb.y), so only the draw's bounds are allocated, cleared and copied.
   */
  layer(k) {
    const lb = this.lb;
    let c = this.layers[k];
    if (!c || c.width < lb.w || c.height < lb.h) {
      const w = Math.max(c ? c.width : 0, Math.ceil(lb.w / 64) * 64), h = Math.max(c ? c.height : 0, Math.ceil(lb.h / 64) * 64);
      c = this.layers[k] = typeof OffscreenCanvas !== 'undefined'
        ? new OffscreenCanvas(w, h)
        : Object.assign(document.createElement('canvas'), { width: w, height: h });
    }
    const lc = c.getContext('2d');
    lc.setTransform(1, 0, 0, 1, 0, 0);
    lc.globalCompositeOperation = 'source-over';
    lc.globalAlpha = 1; lc.filter = 'none';
    lc.shadowColor = 'rgba(0,0,0,0)'; lc.shadowBlur = 0; lc.shadowOffsetX = 0; lc.shadowOffsetY = 0;
    lc.clearRect(0, 0, lb.w, lb.h);
    return c;
  }

  /** The current matrix for drawing into a layer (device space shifted to the layer's origin). */
  layerMatrix() { return mul([1, 0, 0, 1, -this.lb.x, -this.lb.y], this.m); }

  /** Copies the working rect of img onto c (offset by dx, dy); the main canvas is in device space. */
  blit(c, img, dx = 0, dy = 0) {
    const { x, y, w, h } = this.lb;
    if (c === this.ctx) c.drawImage(img, 0, 0, w, h, x + dx, y + dy, w, h);
    else if (img === this.ctx.canvas) c.drawImage(img, x, y, w, h, dx, dy, w, h);
    else c.drawImage(img, 0, 0, w, h, dx, dy, w, h);
  }

  canvasBounds() { return { x: 0, y: 0, w: this.width, h: this.height }; }

  /** Device-space bounds (integer, clipped to the canvas) of a draw and its image filter; null when empty. */
  deviceBounds(sh, style, imf) {
    const p = this.p, m = this.m;
    let l = Infinity, t = Infinity, r = -Infinity, b = -Infinity;
    const add = (x, y) => { if (x < l) l = x; if (x > r) r = x; if (y < t) t = y; if (y > b) b = y; };
    if (sh.kind === 'rect') { add(sh.l, sh.t); add(sh.r, sh.b); }
    else if (sh.kind === 'path') {
      if (!sh.model) return this.canvasBounds();
      const pts = sh.model.pts;
      for (let i = 0; i < pts.length; i += 2) add(pts[i], pts[i + 1]);
      for (const a of sh.model.arcs) { add(a.cx - a.rx - a.ry, a.cy - a.rx - a.ry); add(a.cx + a.rx + a.ry, a.cy + a.rx + a.ry); }
    } else {
      const size = sh.font.size * Math.max(1, Math.abs(sh.font.scaleX)) * (1 + Math.abs(sh.font.skewX));
      for (const [str, px, py] of sh.ops.items) { add(px - size, py - 1.5 * size); add(px + size * 1.5 * str.length, py + size); }
    }
    if (l > r) return null;
    if (style !== FILL) {
      const w = (p.width > 0 ? p.width : 1 / this.scale()) * Math.max(1, p.miter) / 2 + 1;
      l -= w; t -= w; r += w; b += w;
    }
    let x0 = Infinity, y0 = Infinity, x1 = -Infinity, y1 = -Infinity;
    for (const [x, y] of [[l, t], [r, t], [l, b], [r, b]]) {
      const dx = mapX(m, x, y), dy = mapY(m, x, y);
      x0 = Math.min(x0, dx); x1 = Math.max(x1, dx); y0 = Math.min(y0, dy); y1 = Math.max(y1, dy);
    }
    const grow = this.filterMargin(imf, 0) + 2;
    x0 = Math.max(0, Math.floor(x0 - grow)); y0 = Math.max(0, Math.floor(y0 - grow));
    x1 = Math.min(this.width, Math.ceil(x1 + grow)); y1 = Math.min(this.height, Math.ceil(y1 + grow));
    if (!(x1 > x0 && y1 > y0)) return null;
    return { x: x0, y: y0, w: x1 - x0, h: y1 - y0 };
  }

  /** How far (device pixels) an image filter can spread a draw. */
  filterMargin(f, depth) {
    if (!f || depth > 8) return 0;
    const m = this.m, input = k => (k >= 0 ? this.filterMargin(this.res.get(k), depth + 1) : 0);
    if (f.kind === 'merge') return Math.max(0, ...f.inputs.map(input));
    const own = 3 * this.deviceSigma(f.sx, f.sy, true) +
      (f.kind === 'shadow' ? Math.hypot(m[0] * f.dx + m[2] * f.dy, m[1] * f.dx + m[3] * f.dy) : 0);
    return own + input(f.input);
  }

  /** SkImageFilter graph on a device-space image: drop shadow (+ only), blur, merge. Returns a canvas. */
  applyFilter(f, src, depth) {
    if (!f) return src;
    if (depth > 8) { this.warn('image filter graph too deep'); return src; }
    const input = k => (k >= 0 ? this.applyFilter(this.res.get(k), src, depth + 1) : src);
    const m = this.m;
    if (f.kind === 'merge') {
      // SkMergeImageFilter: the inputs drawn src-over in order
      const imgs = f.inputs.map(input);
      const out = this.layer(this.nextLayer++), oc = out.getContext('2d');
      for (const im of imgs) this.blit(oc, im);
      return out;
    }
    const img = input(f.input);
    const out = this.layer(this.nextLayer++), oc = out.getContext('2d');
    if (f.kind === 'blur') {
      // SkBlurImageFilter: Gaussian of the device sigma (canvas filter lengths are in canvas pixels)
      oc.filter = `blur(${this.deviceSigma(f.sx, f.sy)}px)`;
      this.blit(oc, img);
      oc.filter = 'none';
      return out;
    }
    if (f.kind === 'shadow') {
      // SkDropShadowImageFilter: the input's alpha, colored, offset through the CTM and blurred with the device
      // sigma; the input drawn over it unless shadow-only
      const ox = m[0] * f.dx + m[2] * f.dy, oy = m[1] * f.dx + m[3] * f.dy;
      const tint = this.layer(this.nextLayer++), tc = tint.getContext('2d');
      this.blit(tc, img);
      tc.globalCompositeOperation = 'source-in';
      tc.fillStyle = css(f.color[0], f.color[1], f.color[2], f.color[3]);
      tc.fillRect(0, 0, this.lb.w, this.lb.h);
      tc.globalCompositeOperation = 'source-over';
      const sigma = this.deviceSigma(f.sx, f.sy);
      if (sigma > 0) oc.filter = `blur(${sigma}px)`;
      this.blit(oc, tint, ox, oy);
      oc.filter = 'none';
      if (!f.only) this.blit(oc, img);
      return out;
    }
    return img;
  }

  /** The shape drawn opaque black with the paint's geometry (style, stroke settings, path effect). */
  geometryCoverage(sh, style) {
    const out = this.layer(20), oc = out.getContext('2d');
    oc.setTransform(...this.layerMatrix());
    const p = this.p, saved = { r: p.r, g: p.g, b: p.b, a: p.a, shader: p.shader, cf: p.cf };
    Object.assign(p, { r: 0, g: 0, b: 0, a: 255, shader: -1, cf: -1 });
    try { this.paintShape(oc, sh, style); } finally { Object.assign(p, saved); }
    oc.setTransform(1, 0, 0, 1, 0, 0);
    oc.globalAlpha = 1;
    return out;
  }

  /** A copy of an image with every pixel's color set to black (alpha kept). */
  alphaMask(img) {
    const out = this.layer(20), oc = out.getContext('2d');
    this.blit(oc, img);
    oc.globalCompositeOperation = 'source-in';
    oc.fillStyle = '#000';
    oc.fillRect(0, 0, this.lb.w, this.lb.h);
    oc.globalCompositeOperation = 'source-over';
    return out;
  }

  /**
   * Composites a device-space layer onto the target inside the current clip with Skia's bounded blend:
   * result = blend(src, dst) * coverage + dst * (1 - coverage).
   */
  composite(img, blend, cov) {
    const ctx = this.ctx;
    ctx.save();
    ctx.setTransform(1, 0, 0, 1, 0, 0);
    ctx.globalAlpha = 1;
    ctx.shadowColor = 'rgba(0,0,0,0)';
    if (!cov) {
      ctx.globalCompositeOperation = COMPOSITE[blend];
      this.blit(ctx, img);
    } else if (blend === 0) {
      // Clear: dst * (1 - coverage)
      ctx.globalCompositeOperation = 'destination-out';
      this.blit(ctx, cov);
    } else if (blend === 1) {
      // Src: dst * (1 - coverage) + src * coverage (the layer is src * coverage already)
      ctx.globalCompositeOperation = 'destination-out';
      this.blit(ctx, cov);
      ctx.globalCompositeOperation = 'lighter';
      this.blit(ctx, img);
    } else {
      // modes canvas applies everywhere: blend(src, dst) on a copy of dst, kept where there is coverage,
      // added to dst * (1 - coverage)
      if (blend === 13) this.warn('Modulate blend mode drawn as multiply');
      const tmp = this.layer(21), tc = tmp.getContext('2d');
      this.blit(tc, ctx.canvas);
      tc.globalCompositeOperation = COMPOSITE[blend];
      this.blit(tc, img);
      tc.globalCompositeOperation = 'destination-in';
      this.blit(tc, cov);
      tc.globalCompositeOperation = 'source-over';
      ctx.globalCompositeOperation = 'destination-out';
      this.blit(ctx, cov);
      ctx.globalCompositeOperation = 'lighter';
      this.blit(ctx, tmp);
    }
    ctx.restore();
    this.gen++;
  }
}

/**
 * The run's text split into one string per glyph: characters (code points), with the common Latin ligatures
 * (ffi, ffl, ff, fi, fl) merged when there are fewer glyphs than characters; null when that does not add up
 * (the run is then drawn as one string).
 */
function clusters(text, n) {
  const chars = Array.from(text);
  if (chars.length === n) return chars;
  let need = chars.length - n;
  if (need < 0) return null;
  const out = [];
  for (let i = 0; i < chars.length;) {
    let lig = null;
    if (need > 0) for (const l of ['ffi', 'ffl', 'ff', 'fi', 'fl']) if (l.length - 1 <= need && text.startsWith(l, i)) { lig = l; break; }
    if (lig) { out.push(lig); i += lig.length; need -= lig.length - 1; } else out.push(chars[i++]);
  }
  return out.length === n ? out : null;
}

/**
 * Gradient stops as [offset, css] with Skia's unpremultiplied interpolation: canvas interpolates in
 * premultiplied space, so stops of different alpha get intermediate stops.
 */
function unpremulStops(colors, pos) {
  const out = [];
  const col = c => css(Math.round(c[0]), Math.round(c[1]), Math.round(c[2]), Math.round(c[3]));
  for (let k = 0; k < colors.length; k++) {
    out.push([pos[k], col(colors[k])]);
    if (k + 1 < colors.length && colors[k][3] !== colors[k + 1][3] && pos[k + 1] > pos[k]) {
      const a = colors[k], b = colors[k + 1];
      for (let s = 1; s < 16; s++) {
        const t = s / 16;
        out.push([pos[k] + (pos[k + 1] - pos[k]) * t, col([0, 1, 2, 3].map(i => a[i] + (b[i] - a[i]) * t))]);
      }
    }
  }
  return out;
}

const shared = new Painter();

/** Paints one buffer v2 frame (Float32Array, CSS pixels) on a 2D context whose canvas has dpr pixels per CSS pixel. */
export const paint = (ctx, frame, dpr = 1) => shared.paint(ctx, frame, dpr);

// for tests
export { SkPathModel, parseSvg, cornerPath };
