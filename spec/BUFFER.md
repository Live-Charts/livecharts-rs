# Command buffer v2

> Imported from the LiveCharts JSON spike, where this contract was designed and tested against LiveCharts (C#).
> In this repository, the recorder and the Skia painter are in `oracle/Shim/` (pull request 2). Other paths (the harness, `compare.py`, the Python, Rust and C checks, the
> .NET wasm build, `PLAN-2-3.md`) belong to the spike and are kept as history: they say how a rule was found.

The frame format the recorded SkiaSharpView writes (`oracle/Shim/SkiaSharp.Recording`) and the painters replay
(`oracle/Shim/Painter/BufferPainter.cs` with real SkiaSharp; a Canvas 2D painter for the browser in 2b).
Op codes: `oracle/Shim/BufferFormat/BufferOps.cs` (shared source, no dependency between recorder and painters).

## Model

- A frame is a flat stream of **float32**: an op code, then its arguments. Integers (ids, counts, enums, UTF-16
  code units, glyph ids) are stored as floats; all stay below 2^24, so they are exact. Colors are four floats
  `r g b a` (0..255). Coordinates are the exact float values SkiaSharpView passed to SkiaSharp.
- **One op = one SkiaSharp call.** The recorder does not interpret drawing: `DrawRoundRect` is
  `SKCanvas.DrawRoundRect(rect, rx, ry, paint)`, `ArcToSvg` is `SKPath.ArcTo(rx, ry, rotation, size, dir, x, y)`.
  A Skia painter makes the same calls and gets Skia's own pixels; another painter maps each call to its API.
- **Paint state** is Skia's, not Canvas 2D's: `Paint` sets the whole SKPaint the following draws use (style, color,
  stroke, blend mode, effects). It is written only when it changes, and it is not part of save/restore.
- **Resources** (shaders, color filters, image filters, path effects, typefaces, fonts, paths) are defined once
  per frame with an id, before their first use, and referenced by id (`-1` = none). Ids share one counter per
  frame. A frame is self-contained: ids restart at 0 on the next frame.
- Strings (text, SVG path data, family names) are `length` followed by `length` UTF-16 code units.
- Enums use SkiaSharp 2.88's numeric values (`SKBlendMode`, `SKPaintStyle`, `SKStrokeCap`, `SKStrokeJoin`,
  `SKShaderTileMode`, `SKClipOperation`, `SKPathFillType`, `SKPathDirection`, `SKPathArcSize`, `SKFontEdging`,
  `SKFontHinting`, `SKFontStyleSlant`, `SKPointMode`).

## Ops

| code | op | arguments | SkiaSharp call |
|---|---|---|---|
| 1 | `Begin` | version(=2) width height | first op of every frame |
| 2 | `Save` | | `canvas.Save()` |
| 3 | `Restore` | | `canvas.Restore()` |
| 4 | `RestoreToCount` | count | `canvas.RestoreToCount(count)` |
| 5 | `Translate` | dx dy | `canvas.Translate(dx, dy)` |
| 6 | `Scale` | sx sy | `canvas.Scale(sx, sy)` |
| 7 | `Concat` | scaleX skewX transX skewY scaleY transY persp0 persp1 persp2 | `canvas.Concat(ref matrix)` |
| 8 | `SetMatrix` | 9 floats, as `Concat` | `canvas.SetMatrix(matrix)` |
| 9 | `RotateDegrees` | degrees | `canvas.RotateDegrees(degrees)` |
| 10 | `ClipRect` | l t r b clipOp antialias | `canvas.ClipRect(rect, op, aa)` |
| 11 | `ClipPath` | pathId clipOp antialias | `canvas.ClipPath(path, op, aa)` |
| 12 | `Clear` | r g b a | `canvas.Clear(color)` |
| 13 | `Skew` | sx sy | `canvas.Skew(sx, sy)` |
| 20 | `Paint` | style r g b a strokeWidth cap join miter antialias blendMode shaderId colorFilterId imageFilterId pathEffectId dither | the SKPaint of the next draws |
| 30 | `LinearGradient` | id x0 y0 x1 y1 tileMode n colors(4n) hasPos pos(n, if hasPos) | `SKShader.CreateLinearGradient` |
| 31 | `RadialGradient` | id cx cy radius tileMode n colors(4n) hasPos pos(n, if hasPos) | `SKShader.CreateRadialGradient` |
| 32 | `BlendColorFilter` | id r g b a blendMode | `SKColorFilter.CreateBlendMode` |
| 33 | `DropShadowFilter` | id dx dy sigmaX sigmaY r g b a inputId | `SKImageFilter.CreateDropShadow` |
| 34 | `BlurFilter` | id sigmaX sigmaY inputId | `SKImageFilter.CreateBlur` |
| 35 | `MergeFilter` | id n inputIds(n) | `SKImageFilter.CreateMerge` |
| 36 | `DashEffect` | id n intervals(n) phase | `SKPathEffect.CreateDash` |
| 37 | `CornerEffect` | id radius | `SKPathEffect.CreateCorner` |
| 38 | `Typeface` | id origin reqWeight reqWidth reqSlant reqCodepoint reqName weight width slant family | see Text |
| 39 | `Font` | id typefaceId size scaleX skewX edging hinting flags | `new SKFont(typeface, size, scaleX, skewX) { ... }` |
| 40 | `Path` | id fillType count verbs(count floats) | an `SKPath` built by the calls below |
| 41 | `DropShadowOnlyFilter` | as `DropShadowFilter` | `SKImageFilter.CreateDropShadowOnly` |
| 50 | `DrawRect` | l t r b | `canvas.DrawRect(rect, paint)` |
| 51 | `DrawRoundRect` | l t r b rx ry | `canvas.DrawRoundRect(rect, rx, ry, paint)` |
| 52 | `DrawOval` | l t r b | `canvas.DrawOval(rect, paint)` |
| 53 | `DrawCircle` | cx cy r | `canvas.DrawCircle(cx, cy, r, paint)` |
| 54 | `DrawLine` | x0 y0 x1 y1 | `canvas.DrawLine(...)` (always stroked, as in Skia) |
| 55 | `DrawPath` | pathId | `canvas.DrawPath(path, paint)` |
| 56 | `DrawTextBlob` | x y fontId n glyphs(n) positions(2n) text | positioned glyph run (see Text) |
| 57 | `DrawText` | x y fontId text | `canvas.DrawText(SKTextBlob.Create(text, font), x, y, paint)` |
| 58 | `DrawPaint` | | `canvas.DrawPaint(paint)` |
| 59 | `DrawPoints` | pointMode n points(2n) | `canvas.DrawPoints(mode, points, paint)` |

`Font` flags: 1 subpixel, 2 linearMetrics, 4 embolden, 8 baselineSnap, 16 forceAutoHinting, 32 embeddedBitmaps.

### Path verbs (inside `Path`)

| code | verb | arguments | SKPath call |
|---|---|---|---|
| 1 | `MoveTo` | x y | `MoveTo` |
| 2 | `LineTo` | x y | `LineTo` |
| 3 | `QuadTo` | x1 y1 x2 y2 | `QuadTo` |
| 4 | `ConicTo` | x1 y1 x2 y2 w | `ConicTo` |
| 5 | `CubicTo` | x1 y1 x2 y2 x3 y3 | `CubicTo` |
| 6 | `Close` | | `Close` |
| 7 | `ArcToOval` | l t r b startAngle sweepAngle forceMoveTo | `ArcTo(oval, start, sweep, forceMoveTo)` |
| 8 | `ArcToTangent` | x1 y1 x2 y2 radius | `ArcTo(p1, p2, radius)` (PostScript `arct`) |
| 9 | `ArcToSvg` | rx ry xAxisRotate largeArc sweepDirection x y | `ArcTo(r, rotation, size, direction, xy)` (SVG `A`) |
| 10 | `AddCircle` | cx cy r direction | `AddCircle` |
| 11 | `AddRect` | l t r b direction | `AddRect` |
| 12 | `AddOval` | l t r b direction | `AddOval` |
| 13 | `AddRoundRect` | l t r b rx ry direction | `AddRoundRect(rect, rx, ry, dir)` |
| 14 | `Svg` | text | `SKPath.ParseSvgPathData(text)` appended (the whole path when it is the only verb) |
| 15 | `AddArc` | l t r b startAngle sweepAngle | `AddArc` |
| 16..19 | `RMoveTo` `RLineTo` `RCubicTo` `RQuadTo` | relative forms | `RMoveTo`... |
| 20 | `Reset` | | `Reset` |

A path is defined once per frame and version: the recorder re-defines it only if it changed since it was last
written in the frame (a map's land paths are drawn as fill and stroke from one definition).

### Text

- `Typeface` records **how** the typeface was obtained, for painters with the same font system:
  `origin` 0 = `SKTypeface.Default`, 1 = `SKTypeface.FromFamilyName(reqName, reqWeight, reqWidth, reqSlant)`,
  2 = `SKFontManager.Default.MatchCharacter(reqName or null, style, null, reqCodepoint)` (fallback fonts for
  characters the label's typeface lacks). Then **what** it resolved to (family, weight, width, slant) for
  painters that choose fonts by name (CSS).
- `DrawTextBlob` is how SkiaSharpView draws every label: HarfBuzz glyph ids and positions (a single positioned run,
  relative to x y; LabelGeometry truncates x y to integers) plus the **source text** of the run (`text`, possibly
  empty when unknown; the recorder attaches the string SkiaSharp.HarfBuzz just shaped). A Skia painter draws the
  glyphs; a browser draws the string with the font's family/size at x + positions[0].
- `DrawText` comes from the legacy `canvas.DrawText(string, x, y, paint)` (spec drawing commands): text laid out
  by Skia from the font.
- Layout (widths, line height, cap height) is computed by the recorder through its text backend, not stored:
  the buffer only carries final positions.

### From v1 (24 ops, `src/LiveChartsCore.Canvas`)

| v1 | v2 |
|---|---|
| Clear, Save, Restore, Clip (rect), Transform | `Clear`, `Save` / `Restore` / `RestoreToCount`, `ClipRect` (+ op, antialias), `Concat` (full 3x3), plus `Translate` / `Scale` / `RotateDegrees` / `Skew` / `SetMatrix` / `ClipPath` |
| FillStyle, StrokeStyle (color + width), Alpha, Shadow | `Paint` (style, color, width, cap, join, miter, antialias, blend mode, dither) + resources: gradients, `BlendColorFilter` (opacity masks), `DropShadowFilter` / `BlurFilter` / `MergeFilter`, `DashEffect` / `CornerEffect` |
| FillRect, StrokeRect, FillRRect, StrokeRRect, Line, Circle | `DrawRect`, `DrawRoundRect`, `DrawLine`, `DrawCircle`, `DrawOval`, `DrawPoints`, `DrawPaint` (fill vs stroke comes from `Paint`) |
| BeginPath, MoveTo, LineTo, CubicTo, Arc (center form), ClosePath, FillPath, StrokePath | `Path` definitions (move/line/quad/conic/cubic/close, both `ArcTo` forms plus the SVG arc, add-shape verbs, SVG text, fill type) + `DrawPath` / `ClipPath` |
| Text (string, size, color) | `Typeface` + `Font` resources, `DrawTextBlob` (glyph run + source text), `DrawText` |

## Recorder notes (what the shim computes itself)

SkiaSharpView reads a few values back from SkiaSharp; the shim computes them as Skia m88 does, checked bit for bit
against real SkiaSharp (`ParityRecorded check`: 6,014 SVG paths incl. every path of the specs and `SVGPoints`, and
40,000 matrix products/inverses, all identical):
- `SKPath.GetTightBounds` is SkPathOps' `TightBounds` (not `computeTightBounds`): ported with the edge builder
  (order reduction, chops at max curvature, complex cubic breaks) and the double-precision segment bounds.
- `SKPath.ParseSvgPathData` (SkParsePath) and the SVG arc → conics conversion (`SkPath::arcTo`), for those bounds.
  Skia's compiled code gets sine and cosine of one angle from a single sincos call; on macOS that is
  `__sincosf_stret`, which differs from `sinf`/`cosf` in the last bit for ~1% of inputs, so .NET hosts install
  the platform function (`SkiaText/NativeMath.cs`, hook `ShimMath.SinCos`).
- `SKMatrix.Concat` / `Invert` / `MapRect` (SkMatrix type-mask fast paths, double-precision products).
- `SKCanvas.LocalClipBounds` / `DeviceClipBounds` (gradients are sized from them): SkM44 pre-operations for the
  matrix, BW clips rounded, AA clips rounded out, local bounds = device bounds outset by 1 and inverse-mapped.
- Text: typeface lookup, glyph coverage, font metrics and HarfBuzz shaping go through `ITextBackend`
  (`SkiaText/SkiaTextBackend.cs`: real SkiaSharp 2.88.9 + HarfBuzz under the extern alias `RealSkia`).
- Approximate, never read back by SkiaSharpView in a way that changes pixels: `SKPath.Contains` (map hover hit
  test: nonzero/even-odd winding, lines exact, curves flattened into 64 segments; 59,998 of 60,000 random tests agree
  with Skia), clip bounds under rotation or with clip paths (path bounds), the geometry of
  oval/tangent arcs (only their end points matter, for later relative verbs).
