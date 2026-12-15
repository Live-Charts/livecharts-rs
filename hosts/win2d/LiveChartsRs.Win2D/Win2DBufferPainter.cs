using System.Collections.Concurrent;
using System.Numerics;
using Microsoft.Graphics.Canvas;
using Microsoft.Graphics.Canvas.Brushes;
using Microsoft.Graphics.Canvas.Effects;
using Microsoft.Graphics.Canvas.Geometry;
using Microsoft.Graphics.Canvas.Text;
using Windows.Foundation;
using Windows.UI;

namespace LiveChartsRs.Win2D;

/// <summary>
/// Paints drawing-command buffer v2 frames (spec/BUFFER.md: one op per SkiaSharp call, recorded in logical pixels)
/// on a Win2D <see cref="CanvasDrawingSession"/>. Each op is replayed with Skia's semantics on Direct2D:
/// <list type="bullet">
/// <item>Skia's total matrix and save stack (matrix + clip layers); clips as Win2D layers (rect, path, difference),
/// non-antialiased rect clips snapped to device pixels as Skia's BW clips are;</item>
/// <item>the paint is Skia's (not part of save/restore): fill, stroke, stroke-and-fill, hairlines (width 0 = one
/// device pixel), caps, joins, miter limits, dashes (Skia's intervals in units, Direct2D's in stroke widths), the
/// corner path effect (SkCornerPathEffect, ported), blend modes SrcOver, Src and Plus (others approximated and
/// counted);</item>
/// <item>paths rebuilt as SkPath builds them (<see cref="SkPath"/>: the arcTo forms, add-shape verbs, SVG path data),
/// conics cut into quads at a quarter device pixel;</item>
/// <item>linear and radial gradients with straight-alpha interpolation and tile modes, the DstIn color filter
/// (SkiaSharpView's opacity masks), image filters (drop shadow, blur, merge) through a command list and Win2D
/// effects;</item>
/// <item>text: DrawTextBlob's positioned code points as a DirectWrite glyph run of the face the label was measured
/// with (<see cref="Win2DFonts"/>; DirectWrite's fallback for missing characters), DrawText laid out by the font's
/// advances, Skia's fake bold as an outline stroke.</item>
/// </list>
/// Pixels are not Skia's: Direct2D antialiases and rasterizes text differently. Not thread-safe: one painter per
/// drawing surface.
/// </summary>
public sealed class Win2DBufferPainter : IDisposable
{
    private const int Version = 2;

    /// <summary>What the painter approximated, counted over every frame (blend modes, perspective, ...).</summary>
    public static ConcurrentDictionary<string, int> Approximations { get; } = new();

    private readonly Dictionary<int, object?> _res = [];
    private readonly Stack<(Matrix3x2 Sk, int Layers)> _stack = new();
    private readonly List<CanvasActiveLayer> _layers = [];
    private readonly List<IDisposable> _pending = [];
    private readonly Dictionary<(int, int, float, bool), CanvasStrokeStyle> _strokes = [];
    private readonly Dictionary<int, CanvasGeometry> _geometries = [];
    private CanvasDrawingSession _ds = null!;
    private CanvasDevice? _device;
    private CanvasSolidColorBrush? _solid;
    private Matrix3x2 _sk;       // Skia's total matrix (local -> logical pixels)
    private Matrix3x2 _m;        // the device matrix: _sk * scale (local -> device pixels)
    private float _scale;
    private float _width, _height; // the frame's size in device pixels
    private PaintState _p;

    private struct PaintState
    {
        public int Style; // 0 fill, 1 stroke, 2 stroke and fill
        public Color Color;
        public float Width, Miter;
        public int Cap, Join, Blend, Shader, ColorFilter, ImageFilter, PathEffect;
        public bool Antialias;
    }

    private sealed record Gradient(bool Linear, float X0, float Y0, float X1, float Y1, float Radius, int Tile, Color[] Colors, float[]? Positions);
    private sealed record BlendFilter(Color Color, int Mode);
    private sealed record ShadowFilter(float Dx, float Dy, float Sx, float Sy, Color Color, int Input, bool Only);
    private sealed record BlurFilter(float Sx, float Sy, int Input);
    private sealed record MergeFilter(int[] Inputs);
    private sealed record Dash(float[] Intervals, float Phase);
    private sealed record Corner(float Radius);
    private sealed record Typeface(string Family, int Weight, int Width, int Slant);
    private sealed record Font(Typeface Typeface, CanvasFontFace Face, float Size, float ScaleX, float SkewX, int Edging, int Flags);
    private sealed class PathEntry(SkPath path, int fill)
    {
        public SkPath Path { get; } = path;
        public int Fill { get; } = fill;
        public SkPath? Cornered;
        public float CornerRadius;
    }

    private static void Approx(string what) => Approximations.AddOrUpdate(what, 1, (_, n) => n + 1);

    /// <summary>
    /// Paints <paramref name="frame"/> on <paramref name="ds"/>, at <paramref name="scale"/> device pixels per logical
    /// pixel (the frame is recorded in logical pixels). The session's units are set to pixels while painting; its
    /// transform and blend are restored. Throws <see cref="InvalidDataException"/> for a malformed frame.
    /// </summary>
    public void Paint(CanvasDrawingSession ds, ReadOnlySpan<float> frame, float scale)
    {
        foreach (var d in _pending) d.Dispose();
        _pending.Clear();
        if (_device != ds.Device)
        {
            DisposeDeviceResources();
            _device = ds.Device;
        }
        if (frame.Length == 0) return;
        _ds = ds;
        _scale = scale > 0 && float.IsFinite(scale) ? scale : 1;
        _solid ??= new CanvasSolidColorBrush(ds, Color.FromArgb(255, 0, 0, 0));
        var units = ds.Units;
        var transform = ds.Transform;
        ds.Units = CanvasUnits.Pixels;
        SetMatrix(Matrix3x2.Identity);
        _p = new PaintState { Color = Color.FromArgb(255, 0, 0, 0), Miter = 4, Blend = 3, Shader = -1, ColorFilter = -1, ImageFilter = -1, PathEffect = -1 };
        _stack.Clear();
        try
        {
            Run(new Reader(frame));
        }
        finally
        {
            for (var i = _layers.Count - 1; i >= 0; i--) _layers[i].Dispose();
            _layers.Clear();
            foreach (var g in _geometries.Values) _pending.Add(g);
            _geometries.Clear();
            foreach (var r in _res.Values)
                if (r is IDisposable d) _pending.Add(d);
            _res.Clear();
            ds.Blend = CanvasBlend.SourceOver;
            ds.Transform = transform;
            ds.Units = units;
        }
    }

    private void SetMatrix(Matrix3x2 sk)
    {
        _sk = sk;
        _m = sk * Matrix3x2.CreateScale(_scale);
        _ds.Transform = _m;
    }

    /// <summary>SkCanvas::concat: <paramref name="n"/> applies first.</summary>
    private void Concat(Matrix3x2 n) => SetMatrix(n * _sk);

    private void Run(Reader r)
    {
        while (!r.End)
        {
            var op = r.Int();
            switch (op)
            {
                case 1: // Begin
                    if (r.Int() != Version) throw new InvalidDataException("buffer version: 2 expected");
                    _width = MathF.Ceiling(r.F() * _scale);
                    _height = MathF.Ceiling(r.F() * _scale);
                    break;
                case 2: _stack.Push((_sk, _layers.Count)); break; // Save
                case 3: RestoreTo(_stack.Count); break; // Restore (a no-op at save count 1)
                case 4: RestoreTo(Math.Max(1, r.Int())); break; // RestoreToCount
                case 5: Concat(Matrix3x2.CreateTranslation(r.F(), r.F())); break; // Translate
                case 6: Concat(Matrix3x2.CreateScale(r.F(), r.F())); break; // Scale
                case 7: Concat(r.Matrix()); break; // Concat
                case 8: SetMatrix(r.Matrix()); break; // SetMatrix
                case 9: Concat(Matrix3x2.CreateRotation(r.F() * MathF.PI / 180)); break; // RotateDegrees
                case 13: { float sx = r.F(), sy = r.F(); Concat(new Matrix3x2(1, sy, sx, 1, 0, 0)); break; } // Skew
                case 10: { var rect = r.Rect(); int cop = r.Int(); var aa = r.Bool(); ClipRect(rect, cop, aa); break; } // ClipRect
                case 11: { int id = r.Int(), cop = r.Int(); var aa = r.Bool(); ClipPath(id, cop, aa); break; } // ClipPath
                case 12: Clear(r.Color()); break; // Clear
                case 20: // Paint
                    _p.Style = r.Int();
                    _p.Color = r.Color();
                    _p.Width = r.F();
                    _p.Cap = r.Int();
                    _p.Join = r.Int();
                    _p.Miter = r.F();
                    _p.Antialias = r.Bool();
                    _p.Blend = r.Int();
                    _p.Shader = r.Int();
                    _p.ColorFilter = r.Int();
                    _p.ImageFilter = r.Int();
                    _p.PathEffect = r.Int();
                    r.Skip(1); // dither
                    break;
                case 30: // LinearGradient
                case 31: // RadialGradient
                {
                    var id = r.Int();
                    var linear = op == 30;
                    float x0 = r.F(), y0 = r.F(), x1 = 0, y1 = 0, radius = 0;
                    if (linear) { x1 = r.F(); y1 = r.F(); }
                    else radius = r.F();
                    var tile = r.Int();
                    var n = r.Int();
                    var colors = new Color[n];
                    for (var k = 0; k < n; k++) colors[k] = r.Color();
                    float[]? pos = null;
                    if (r.Bool())
                    {
                        pos = new float[n];
                        for (var k = 0; k < n; k++) pos[k] = r.F();
                    }
                    _res[id] = new Gradient(linear, x0, y0, x1, y1, radius, tile, colors, pos);
                    break;
                }
                case 32: { var id = r.Int(); var c = r.Color(); _res[id] = new BlendFilter(c, r.Int()); break; } // BlendColorFilter
                case 33: // DropShadowFilter
                case 41: // DropShadowOnlyFilter
                {
                    var id = r.Int();
                    float dx = r.F(), dy = r.F(), sx = r.F(), sy = r.F();
                    var c = r.Color();
                    _res[id] = new ShadowFilter(dx, dy, sx, sy, c, r.Int(), op == 41);
                    break;
                }
                case 34: { var id = r.Int(); float sx = r.F(), sy = r.F(); _res[id] = new BlurFilter(sx, sy, r.Int()); break; } // BlurFilter
                case 35: // MergeFilter
                {
                    var id = r.Int();
                    var inputs = new int[r.Int()];
                    for (var k = 0; k < inputs.Length; k++) inputs[k] = r.Int();
                    _res[id] = new MergeFilter(inputs);
                    break;
                }
                case 36: // DashEffect
                {
                    var id = r.Int();
                    var intervals = new float[r.Int()];
                    for (var k = 0; k < intervals.Length; k++) intervals[k] = r.F();
                    var phase = r.F();
                    // SkDashPathEffect::Make: no effect for an odd count, a negative interval or a zero length
                    var ok = intervals.Length >= 2 && intervals.Length % 2 == 0 && intervals.All(v => v >= 0) && intervals.Sum() > 0;
                    _res[id] = ok ? new Dash(intervals, phase) : null;
                    break;
                }
                case 37: { var id = r.Int(); var radius = r.F(); _res[id] = radius > 0 ? new Corner(radius) : null; break; } // CornerEffect
                case 38: // Typeface
                {
                    var id = r.Int();
                    r.Skip(5); // origin, requested weight, width, slant, codepoint
                    r.Text(); // requested name
                    int weight = r.Int(), width = r.Int(), slant = r.Int();
                    _res[id] = new Typeface(r.Text(), weight, width, slant);
                    break;
                }
                case 39: // Font
                {
                    var id = r.Int();
                    var tf = _res.GetValueOrDefault(r.Int()) as Typeface ?? new Typeface(Win2DFonts.DefaultFamily, 400, 5, 0);
                    float size = r.F(), scaleX = r.F(), skewX = r.F();
                    var edging = r.Int();
                    r.Skip(1); // hinting
                    var flags = r.Int();
                    _res[id] = new Font(tf, Win2DFonts.MatchOrDefault(tf.Family, tf.Weight, tf.Width, tf.Slant), size, scaleX, skewX, edging, flags);
                    break;
                }
                case 40: // Path
                {
                    int id = r.Int(), fill = r.Int(), count = r.Int();
                    _res[id] = new PathEntry(ReadPath(r.Slice(count)), fill);
                    if (_geometries.Remove(id, out var old)) _pending.Add(old);
                    break;
                }
                case 50: DrawShape(Shape.Rect(r.Rect())); break; // DrawRect
                case 51: // DrawRoundRect
                {
                    float l = r.F(), t = r.F(), rr = r.F(), b = r.F(), rx = r.F(), ry = r.F();
                    var q = SkPath.RRect(l, t, rr, b, rx, ry);
                    if (q.Type is RRectType.Rect or RRectType.Empty) DrawShape(Shape.Rect(Sorted(l, t, rr, b)));
                    else if (q.Type == RRectType.Oval) DrawShape(Shape.Oval(new Rect(q.L, q.T, q.R - q.L, q.B - q.T)));
                    else DrawShape(new Shape(ShapeKind.RoundRect, new Rect(q.L, q.T, q.R - q.L, q.B - q.T), q.Rx, q.Ry));
                    break;
                }
                case 52: DrawShape(Shape.Oval(Sorted(r.F(), r.F(), r.F(), r.F()))); break; // DrawOval
                case 53: // DrawCircle
                {
                    float cx = r.F(), cy = r.F(), radius = MathF.Max(0, r.F());
                    DrawShape(Shape.Oval(new Rect(cx - radius, cy - radius, 2 * radius, 2 * radius)));
                    break;
                }
                case 54: DrawShape(new Shape(ShapeKind.Line, default, r.F(), r.F(), r.F(), r.F()), 1); break; // DrawLine: always stroked
                case 55: // DrawPath
                {
                    var pid = r.Int();
                    if (_res.GetValueOrDefault(pid) is PathEntry e) DrawShape(new Shape(ShapeKind.Path, default, Path: e, PathId: pid));
                    break;
                }
                case 56: // DrawTextBlob
                {
                    float x = r.F(), y = r.F();
                    var font = _res.GetValueOrDefault(r.Int()) as Font;
                    var n = r.Int();
                    var glyphs = r.Slice(n);
                    var positions = r.Slice(2 * n);
                    var text = r.Text();
                    if (font is not null && n > 0) DrawTextBlob(font, x, y, glyphs, positions, text);
                    break;
                }
                case 57: // DrawText
                {
                    float x = r.F(), y = r.F();
                    var font = _res.GetValueOrDefault(r.Int()) as Font;
                    var text = r.Text();
                    if (font is not null && text.Length > 0) DrawText(font, x, y, text);
                    break;
                }
                case 58: DrawPaint(); break; // DrawPaint
                case 59: // DrawPoints
                {
                    var mode = r.Int();
                    var n = r.Int();
                    var pts = r.Slice(2 * n);
                    DrawPoints(mode, pts);
                    break;
                }
                default:
                    throw new InvalidDataException($"unknown op {op} at {r.Position - 1}");
            }
        }
    }

    // ------------------------------------------------------------------------------------------ state

    private void RestoreTo(int count)
    {
        // SkCanvas::restoreToCount: pops saves until the save count (stack + 1) is count
        var sk = _sk;
        while (_stack.Count >= count && _stack.Count > 0)
        {
            var (m, layers) = _stack.Pop();
            sk = m;
            for (var i = _layers.Count - 1; i >= layers; i--)
            {
                _layers[i].Dispose();
                _layers.RemoveAt(i);
            }
        }
        SetMatrix(sk);
    }

    private bool AxisAligned => _m.M12 == 0 && _m.M21 == 0;

    private static Rect Sorted(float l, float t, float r, float b) =>
        new(MathF.Min(l, r), MathF.Min(t, b), MathF.Abs(r - l), MathF.Abs(b - t));

    private void ClipRect(Rect rect, int op, bool aa)
    {
        if (op == 1 && !aa && AxisAligned)
        {
            // SkRasterClip (BW): the device rect rounded to whole pixels
            var a = Vector2.Transform(new Vector2((float)rect.Left, (float)rect.Top), _m);
            var b = Vector2.Transform(new Vector2((float)rect.Right, (float)rect.Bottom), _m);
            float x0 = MathF.Floor(MathF.Min(a.X, b.X) + 0.5f), x1 = MathF.Floor(MathF.Max(a.X, b.X) + 0.5f);
            float y0 = MathF.Floor(MathF.Min(a.Y, b.Y) + 0.5f), y1 = MathF.Floor(MathF.Max(a.Y, b.Y) + 0.5f);
            _ds.Transform = Matrix3x2.Identity;
            _ds.Antialiasing = CanvasAntialiasing.Aliased;
            _layers.Add(_ds.CreateLayer(1f, new Rect(x0, y0, MathF.Max(0, x1 - x0), MathF.Max(0, y1 - y0))));
            _ds.Transform = _m;
            return;
        }
        _ds.Antialiasing = aa ? CanvasAntialiasing.Antialiased : CanvasAntialiasing.Aliased;
        if (op == 1)
        {
            _layers.Add(_ds.CreateLayer(1f, rect));
            return;
        }
        var outside = Outside();
        var inner = CanvasGeometry.CreateRectangle(_ds, rect);
        var g = outside.CombineWith(inner, Matrix3x2.Identity, CanvasGeometryCombine.Exclude);
        _pending.Add(outside);
        _pending.Add(inner);
        _pending.Add(g);
        _layers.Add(_ds.CreateLayer(1f, g));
    }

    private void ClipPath(int id, int op, bool aa)
    {
        if (_res.GetValueOrDefault(id) is not PathEntry e) return;
        _ds.Antialiasing = aa ? CanvasAntialiasing.Antialiased : CanvasAntialiasing.Aliased;
        var geometry = Geometry(id, e, e.Path, inverseAllowed: false);
        var inside = op == 1 ? e.Fill < 2 : e.Fill >= 2;
        if (inside)
        {
            _layers.Add(_ds.CreateLayer(1f, geometry));
            return;
        }
        var outside = Outside();
        var g = outside.CombineWith(geometry, Matrix3x2.Identity, CanvasGeometryCombine.Exclude);
        _pending.Add(outside);
        _pending.Add(g);
        _layers.Add(_ds.CreateLayer(1f, g));
    }

    /// <summary>The whole surface (and a margin) in local coordinates.</summary>
    private CanvasGeometry Outside() => CanvasGeometry.CreateRectangle(_ds, Inverse(new Rect(-1, -1, _width + 2, _height + 2)));

    /// <summary>The local bounds of a device rect.</summary>
    private Rect Inverse(Rect device)
    {
        if (!Matrix3x2.Invert(_m, out var inv)) return device;
        Span<Vector2> pts =
        [
            Vector2.Transform(new Vector2((float)device.Left, (float)device.Top), inv),
            Vector2.Transform(new Vector2((float)device.Right, (float)device.Top), inv),
            Vector2.Transform(new Vector2((float)device.Right, (float)device.Bottom), inv),
            Vector2.Transform(new Vector2((float)device.Left, (float)device.Bottom), inv),
        ];
        float x0 = float.MaxValue, y0 = float.MaxValue, x1 = float.MinValue, y1 = float.MinValue;
        foreach (var p in pts)
        {
            x0 = MathF.Min(x0, p.X); y0 = MathF.Min(y0, p.Y);
            x1 = MathF.Max(x1, p.X); y1 = MathF.Max(y1, p.Y);
        }
        return new Rect(x0, y0, x1 - x0, y1 - y0);
    }

    /// <summary>SkCanvas::clear = drawColor(color, kSrc): replaces every pixel inside the clip, ignoring the matrix.</summary>
    private void Clear(Color c)
    {
        _ds.Transform = Matrix3x2.Identity;
        if (_layers.Count == 0) _ds.Clear(c);
        else
        {
            _solid!.Color = c;
            _ds.Blend = CanvasBlend.Copy;
            _ds.FillRectangle(new Rect(0, 0, _width, _height), _solid);
            _ds.Blend = CanvasBlend.SourceOver;
        }
        _ds.Transform = _m;
    }

    // ------------------------------------------------------------------------------------------ paths

    private SkPath ReadPath(ReadOnlySpan<float> data)
    {
        var r = new Reader(data);
        var p = new SkPath();
        var first = true;
        while (!r.End)
        {
            var v = r.Int();
            switch (v)
            {
                case 1: p.MoveTo(r.F(), r.F()); break;
                case 2: p.LineTo(r.F(), r.F()); break;
                case 3: p.QuadTo(r.F(), r.F(), r.F(), r.F()); break;
                case 4: p.ConicTo(r.F(), r.F(), r.F(), r.F(), r.F()); break;
                case 5: p.CubicTo(r.F(), r.F(), r.F(), r.F(), r.F(), r.F()); break;
                case 6: p.ClosePath(); break;
                case 7: p.ArcToOval(r.F(), r.F(), r.F(), r.F(), r.F(), r.F(), r.Bool()); break;
                case 8: p.ArcToTangent(r.F(), r.F(), r.F(), r.F(), r.F()); break;
                case 9: p.ArcToSvg(r.F(), r.F(), r.F(), r.Int(), r.Int(), r.F(), r.F()); break;
                case 10: p.AddCircle(r.F(), r.F(), r.F(), r.Int()); break;
                case 11: p.AddRect(r.F(), r.F(), r.F(), r.F(), r.Int()); break;
                case 12: p.AddOval(r.F(), r.F(), r.F(), r.F(), r.Int()); break;
                case 13: p.AddRoundRect(r.F(), r.F(), r.F(), r.F(), r.F(), r.F(), r.Int()); break;
                case 14:
                {
                    var parsed = SkPath.ParseSvg(r.Text());
                    if (parsed is null) Approx("invalid SVG path data (skipped)");
                    else if (first && r.End) p = parsed;
                    else p.AddPath(parsed);
                    break;
                }
                case 15: p.AddArc(r.F(), r.F(), r.F(), r.F(), r.F(), r.F()); break;
                case 16: p.RMoveTo(r.F(), r.F()); break;
                case 17: p.RLineTo(r.F(), r.F()); break;
                case 18: p.RCubicTo(r.F(), r.F(), r.F(), r.F(), r.F(), r.F()); break;
                case 19: p.RQuadTo(r.F(), r.F(), r.F(), r.F()); break;
                case 20: p.Reset(); break;
                default: throw new InvalidDataException($"unknown path verb {v}");
            }
            first = false;
        }
        return p;
    }

    /// <summary>Device pixels per local unit (the matrix' mean scale).</summary>
    private float DeviceScale() => MathF.Sqrt(MathF.Abs(_m.M11 * _m.M22 - _m.M12 * _m.M21)) is var s && s > 0 ? s : 1;

    /// <summary>
    /// The path's CanvasGeometry (cached per frame for the path id while the matrix' scale allows its conic
    /// subdivision); inverse fill types become the surface minus the path.
    /// </summary>
    private CanvasGeometry Geometry(int id, PathEntry e, SkPath path, bool inverseAllowed = true)
    {
        var cacheable = id >= 0 && ReferenceEquals(path, e.Path) && path.Weights.Count == 0;
        if (cacheable && _geometries.TryGetValue(id, out var known) && (e.Fill < 2 || !inverseAllowed)) return known;
        var scale = DeviceScale();
        using var pb = new CanvasPathBuilder(_ds);
        pb.SetFilledRegionDetermination(e.Fill is 1 or 3 ? CanvasFilledRegionDetermination.Alternate : CanvasFilledRegionDetermination.Winding);
        var open = false;
        int pi = 0, wi = 0;
        var pts = path.Points;
        float lx = 0, ly = 0;
        foreach (var v in path.Verbs)
        {
            switch (v)
            {
                case SkPath.Move:
                    if (open) pb.EndFigure(CanvasFigureLoop.Open);
                    lx = pts[pi]; ly = pts[pi + 1];
                    pb.BeginFigure(lx, ly);
                    open = true;
                    pi += 2;
                    break;
                case SkPath.Line:
                    lx = pts[pi]; ly = pts[pi + 1];
                    pb.AddLine(lx, ly);
                    pi += 2;
                    break;
                case SkPath.Quad:
                    pb.AddQuadraticBezier(new Vector2(pts[pi], pts[pi + 1]), new Vector2(pts[pi + 2], pts[pi + 3]));
                    lx = pts[pi + 2]; ly = pts[pi + 3];
                    pi += 4;
                    break;
                case SkPath.Conic:
                {
                    float x1 = pts[pi], y1 = pts[pi + 1], x2 = pts[pi + 2], y2 = pts[pi + 3], w = path.Weights[wi++];
                    var level = SkPath.ConicPow2(scale * 4, lx, ly, x1, y1, x2, y2, w); // 1/16 px: strokes too
                    SkPath.ConicToQuads((cx, cy, ex, ey) => pb.AddQuadraticBezier(new Vector2(cx, cy), new Vector2(ex, ey)),
                        lx, ly, x1, y1, x2, y2, w, level);
                    lx = x2; ly = y2;
                    pi += 4;
                    break;
                }
                case SkPath.Cubic:
                    pb.AddCubicBezier(new Vector2(pts[pi], pts[pi + 1]), new Vector2(pts[pi + 2], pts[pi + 3]), new Vector2(pts[pi + 4], pts[pi + 5]));
                    lx = pts[pi + 4]; ly = pts[pi + 5];
                    pi += 6;
                    break;
                case SkPath.Close:
                    if (open) pb.EndFigure(CanvasFigureLoop.Closed);
                    open = false;
                    break;
            }
        }
        if (open) pb.EndFigure(CanvasFigureLoop.Open);
        var geometry = CanvasGeometry.CreatePath(pb);
        if (e.Fill >= 2 && inverseAllowed)
        {
            var outside = Outside();
            var inverse = outside.CombineWith(geometry, Matrix3x2.Identity, CanvasGeometryCombine.Exclude);
            _pending.Add(outside);
            _pending.Add(geometry);
            _pending.Add(inverse);
            return inverse;
        }
        if (cacheable)
        {
            if (_geometries.Remove(id, out var old)) _pending.Add(old);
            _geometries[id] = geometry;
        }
        else _pending.Add(geometry);
        return geometry;
    }

    // ------------------------------------------------------------------------------------------ drawing

    private enum ShapeKind { Rect, RoundRect, Oval, Line, Path, Paint, Text }

    private readonly record struct Shape(ShapeKind Kind, Rect R, float A = 0, float B = 0, float C = 0, float D = 0,
        PathEntry? Path = null, int PathId = -1)
    {
        public static Shape Rect(Rect r) => new(ShapeKind.Rect, r);
        public static Shape Oval(Rect r) => new(ShapeKind.Oval, r);
    }

    private void DrawPaint()
    {
        // SkCanvas::drawPaint: the whole clip, with the paint (as a fill)
        var style = _p.Style;
        _p.Style = 0;
        DrawShape(Shape.Rect(Inverse(new Rect(-1, -1, _width + 2, _height + 2))));
        _p.Style = style;
    }

    private void DrawPoints(int mode, ReadOnlySpan<float> pts)
    {
        var n = pts.Length / 2;
        if (mode == 0)
        {
            // points: squares, or circles with a round cap, filled
            var w = _p.Width > 0 ? _p.Width : 1 / DeviceScale();
            var h = w / 2;
            var style = _p.Style;
            _p.Style = 0;
            for (var k = 0; k < n; k++)
            {
                var rect = new Rect(pts[2 * k] - h, pts[2 * k + 1] - h, w, w);
                DrawShape(_p.Cap == 1 ? Shape.Oval(rect) : Shape.Rect(rect));
            }
            _p.Style = style;
            return;
        }
        if (mode == 1)
        {
            for (var k = 0; k + 1 < n; k += 2)
                DrawShape(new Shape(ShapeKind.Line, default, pts[2 * k], pts[2 * k + 1], pts[2 * k + 2], pts[2 * k + 3]), 1);
            return;
        }
        var path = new SkPath();
        for (var k = 0; k < n; k++)
        {
            if (k == 0) path.MoveTo(pts[0], pts[1]);
            else path.LineTo(pts[2 * k], pts[2 * k + 1]);
        }
        DrawShape(new Shape(ShapeKind.Path, default, Path: new PathEntry(path, 0)), 1);
    }

    /// <summary>One draw with the current paint (style: -1 the paint's, 0 fill, 1 stroke).</summary>
    private void DrawShape(in Shape shape, int style = -1)
    {
        if (style < 0) style = _p.Style;
        switch (_p.Blend)
        {
            case 3: _ds.Blend = CanvasBlend.SourceOver; break; // SrcOver
            case 1: _ds.Blend = CanvasBlend.Copy; break; // Src
            case 12: _ds.Blend = CanvasBlend.Add; break; // Plus
            case 2: return; // Dst: nothing changes
            case 5 when _p.Color.A == 0 && _p.Shader < 0: _ds.Blend = CanvasBlend.Copy; break; // SrcIn with nothing: clears (a transparent chart's background)
            default: Approx($"blend mode {_p.Blend} (drawn as SrcOver)"); _ds.Blend = CanvasBlend.SourceOver; break;
        }
        _ds.Antialiasing = _p.Antialias ? CanvasAntialiasing.Antialiased : CanvasAntialiasing.Aliased;
        var filter = _p.ImageFilter >= 0 ? _res.GetValueOrDefault(_p.ImageFilter) : null;
        if (filter is null)
        {
            Emit(_ds, shape, style);
            _ds.Blend = CanvasBlend.SourceOver;
            return;
        }

        // SkCanvas' AutoLayerForImageFilter: the draw goes into a command list, the filter runs on it in device space
        var list = new CanvasCommandList(_ds);
        using (var s = list.CreateDrawingSession())
        {
            s.Units = CanvasUnits.Pixels;
            s.Transform = _m;
            s.Antialiasing = _ds.Antialiasing;
            Emit(s, shape, style);
        }
        _pending.Add(list);
        var image = ApplyFilter(filter, list, 0);
        _ds.Transform = Matrix3x2.Identity;
        _ds.DrawImage(image);
        _ds.Transform = _m;
        _ds.Blend = CanvasBlend.SourceOver;
    }

    private ICanvasImage ApplyFilter(object? filter, ICanvasImage source, int depth)
    {
        if (depth > 16) return source;
        ICanvasImage Input(int id) => id < 0 ? source : ApplyFilter(_res.GetValueOrDefault(id), source, depth + 1);
        switch (filter)
        {
            case ShadowFilter f:
            {
                // SkDropShadowImageFilter: the sigma and the offset mapped through the matrix
                var input = Input(f.Input);
                var offset = Vector2.TransformNormal(new Vector2(f.Dx, f.Dy), _m);
                var shadow = new ShadowEffect { Source = input, BlurAmount = Sigma(f.Sx, f.Sy), ShadowColor = f.Color, Optimization = EffectOptimization.Quality };
                var moved = new Transform2DEffect { Source = shadow, TransformMatrix = Matrix3x2.CreateTranslation(offset) };
                _pending.Add(shadow);
                _pending.Add(moved);
                if (f.Only) return moved;
                var composite = new CompositeEffect { Sources = { moved, input } };
                _pending.Add(composite);
                return composite;
            }
            case BlurFilter f:
            {
                var blur = new GaussianBlurEffect { Source = Input(f.Input), BlurAmount = Sigma(f.Sx, f.Sy), BorderMode = EffectBorderMode.Soft, Optimization = EffectOptimization.Quality };
                _pending.Add(blur);
                return blur;
            }
            case MergeFilter f:
            {
                var merge = new CompositeEffect();
                foreach (var id in f.Inputs) merge.Sources.Add(Input(id));
                _pending.Add(merge);
                return merge;
            }
            default:
                return source;
        }
    }

    /// <summary>A Skia sigma in device pixels (Win2D's blur amount is the standard deviation).</summary>
    private float Sigma(float sx, float sy)
    {
        float dx = new Vector2(_m.M11, _m.M12).Length() * MathF.Abs(sx), dy = new Vector2(_m.M21, _m.M22).Length() * MathF.Abs(sy);
        if (MathF.Abs(dx - dy) > 1e-3f) Approx("anisotropic blur (mean sigma)");
        return (dx + dy) / 2;
    }

    private void Emit(CanvasDrawingSession s, in Shape shape, int style)
    {
        if (style == 0) { Fill(s, shape); return; }
        if (style == 1) { Stroke(s, shape); return; }
        Fill(s, shape);
        Stroke(s, shape);
    }

    private void Fill(CanvasDrawingSession s, in Shape sh)
    {
        var brush = Brush(s);
        if (brush is null) return;
        switch (sh.Kind)
        {
            case ShapeKind.Rect: s.FillRectangle(sh.R, brush); break;
            case ShapeKind.RoundRect: s.FillRoundedRectangle(sh.R, sh.A, sh.B, brush); break;
            case ShapeKind.Oval:
                s.FillEllipse((float)(sh.R.X + sh.R.Width / 2), (float)(sh.R.Y + sh.R.Height / 2), (float)sh.R.Width / 2, (float)sh.R.Height / 2, brush);
                break;
            case ShapeKind.Path: s.FillGeometry(Geometry(sh.PathId, sh.Path!, sh.Path!.Path), brush); break;
            case ShapeKind.Line: break; // a line has no area
        }
    }

    private void Stroke(CanvasDrawingSession s, in Shape sh)
    {
        var brush = Brush(s);
        if (brush is null) return;
        var hairline = !(_p.Width > 0);
        var w = hairline ? 1 : _p.Width;
        var pe = _p.PathEffect >= 0 ? _res.GetValueOrDefault(_p.PathEffect) : null;
        var style = StrokeStyle(w, pe as Dash, hairline);
        switch (sh.Kind)
        {
            case ShapeKind.Rect: s.DrawRectangle(sh.R, brush, w, style); break;
            case ShapeKind.RoundRect: s.DrawRoundedRectangle(sh.R, sh.A, sh.B, brush, w, style); break;
            case ShapeKind.Oval:
                s.DrawEllipse((float)(sh.R.X + sh.R.Width / 2), (float)(sh.R.Y + sh.R.Height / 2), (float)sh.R.Width / 2, (float)sh.R.Height / 2, brush, w, style);
                break;
            case ShapeKind.Line: s.DrawLine(sh.A, sh.B, sh.C, sh.D, brush, w, style); break;
            case ShapeKind.Path:
            {
                var e = sh.Path!;
                var path = e.Path;
                if (pe is Corner corner)
                {
                    if (e.Cornered is null || e.CornerRadius != corner.Radius)
                    {
                        e.Cornered = e.Path.Corner(corner.Radius);
                        e.CornerRadius = corner.Radius;
                    }
                    path = e.Cornered;
                }
                s.DrawGeometry(Geometry(sh.PathId, e, path), brush, w, style);
                break;
            }
        }
    }

    private CanvasStrokeStyle StrokeStyle(float width, Dash? dash, bool hairline)
    {
        var key = (_p.Cap, _p.Join, _p.Miter, hairline);
        if (dash is null && _strokes.TryGetValue(key, out var known)) return known;
        var cap = _p.Cap switch { 1 => CanvasCapStyle.Round, 2 => CanvasCapStyle.Square, _ => CanvasCapStyle.Flat };
        var style = new CanvasStrokeStyle
        {
            StartCap = cap,
            EndCap = cap,
            DashCap = cap,
            // Skia's miter join turns into a bevel past the limit; a limit <= 1 is always a bevel
            LineJoin = _p.Join switch { 1 => CanvasLineJoin.Round, 2 => CanvasLineJoin.Bevel, _ => _p.Miter <= 1 ? CanvasLineJoin.Bevel : CanvasLineJoin.MiterOrBevel },
            MiterLimit = MathF.Max(1, _p.Miter),
            TransformBehavior = hairline ? CanvasStrokeTransformBehavior.Hairline : CanvasStrokeTransformBehavior.Normal,
        };
        if (dash is not null)
        {
            // Direct2D's dashes are in stroke widths, Skia's in local units
            style.CustomDashStyle = dash.Intervals.Select(v => v / width).ToArray();
            style.DashOffset = dash.Phase / width;
            _pending.Add(style);
            return style;
        }
        return _strokes[key] = style;
    }

    /// <summary>The brush of the current paint: a gradient (the paint's alpha and a DstIn color filter as opacity), or the color.</summary>
    private ICanvasBrush? Brush(ICanvasResourceCreator creator)
    {
        var p = _p;
        var cf = p.ColorFilter >= 0 ? _res.GetValueOrDefault(p.ColorFilter) as BlendFilter : null;
        if (p.Shader >= 0 && _res.GetValueOrDefault(p.Shader) is Gradient g)
        {
            var brush = GradientBrush(creator, g, out var solid);
            if (brush is null)
            {
                var a = (byte)(solid.A * p.Color.A / 255 * (cf is null ? 1 : FilterAlpha(cf)));
                if (a == 0) return null;
                _solid!.Color = Color.FromArgb(a, solid.R, solid.G, solid.B);
                return _solid;
            }
            brush.Opacity = p.Color.A / 255f * (cf is null ? 1 : FilterAlpha(cf));
            _pending.Add((IDisposable)brush);
            return brush;
        }
        var c = p.Color;
        if (cf is not null) c = Color.FromArgb((byte)(c.A * FilterAlpha(cf)), c.R, c.G, c.B);
        if (c.A == 0 && p.Blend is not (1 or 5)) return null;
        _solid!.Color = c;
        return _solid;
    }

    private static float FilterAlpha(BlendFilter cf)
    {
        var a = cf.Color.A / 255f;
        switch (cf.Mode)
        {
            case 2: return 1; // Dst
            case 6: return a; // DstIn: SkiaSharpView's opacity masks
            case 8: return 1 - a; // DstOut
            default: Approx($"color filter mode {cf.Mode} (ignored)"); return 1;
        }
    }

    private static ICanvasBrush? GradientBrush(ICanvasResourceCreator creator, Gradient g, out Color solid)
    {
        solid = default;
        var n = g.Colors.Length;
        if (n == 0) return null;
        if (n == 1) { solid = g.Colors[0]; return null; }
        var degenerate = g.Linear
            ? MathF.Sqrt((g.X1 - g.X0) * (g.X1 - g.X0) + (g.Y1 - g.Y0) * (g.Y1 - g.Y0)) <= 1 / 32768f
            : g.Radius <= 1 / 32768f;
        if (degenerate) { solid = g.Colors[^1]; return null; }
        // SkGradientShaderBase pins each position into [previous, 1]
        var stops = new CanvasGradientStop[n];
        var prev = 0f;
        for (var k = 0; k < n; k++)
        {
            var raw = g.Positions is null ? k / (float)(n - 1) : g.Positions[k];
            prev = MathF.Min(1, MathF.Max(k == 0 ? 0 : prev, raw));
            stops[k] = new CanvasGradientStop { Position = prev, Color = g.Colors[k] };
        }
        if (g.Tile == 3) Approx("decal gradient (drawn as clamp)");
        var edge = g.Tile switch { 1 => CanvasEdgeBehavior.Wrap, 2 => CanvasEdgeBehavior.Mirror, _ => CanvasEdgeBehavior.Clamp };
        return g.Linear
            ? new CanvasLinearGradientBrush(creator, stops, edge, CanvasAlphaMode.Straight) { StartPoint = new(g.X0, g.Y0), EndPoint = new(g.X1, g.Y1) }
            : new CanvasRadialGradientBrush(creator, stops, edge, CanvasAlphaMode.Straight) { Center = new(g.X0, g.Y0), RadiusX = g.Radius, RadiusY = g.Radius };
    }

    // ------------------------------------------------------------------------------------------ text

    /// <summary>
    /// DrawTextBlob: n code points (the engine's glyph ids are code points) at their recorded positions relative to
    /// (x, y); each drawn with the label's face, or DirectWrite's fallback face for a character it lacks.
    /// </summary>
    private void DrawTextBlob(Font font, float x, float y, ReadOnlySpan<float> glyphs, ReadOnlySpan<float> positions, string text)
    {
        var n = glyphs.Length;
        var cps = new uint[n];
        var fromText = 0;
        foreach (var rune in text.EnumerateRunes())
            if (fromText < n) cps[fromText++] = (uint)rune.Value;
        if (fromText != n)
            for (var i = 0; i < n; i++) cps[i] = (uint)glyphs[i]; // the source text does not map: the recorded code points
        var pos = new Vector2[n];
        for (var i = 0; i < n; i++) pos[i] = new Vector2(x + positions[2 * i], y + positions[2 * i + 1]);
        DrawRun(font, cps, pos);
    }

    /// <summary>DrawText (SKTextBlob.Create(text, font)): the font's glyphs at their advances, from (x, y).</summary>
    private void DrawText(Font font, float x, float y, string text)
    {
        var cps = text.EnumerateRunes().Select(r => (uint)r.Value).ToArray();
        var ids = font.Face.GetGlyphIndices(cps);
        var metrics = font.Face.GetGlyphMetrics(ids, false);
        var pos = new Vector2[cps.Length];
        var pen = x;
        for (var i = 0; i < cps.Length; i++)
        {
            pos[i] = new Vector2(pen, y);
            pen += metrics[i].AdvanceWidth * font.Size * font.ScaleX;
        }
        DrawRun(font, cps, pos);
    }

    private void DrawRun(Font font, uint[] cps, Vector2[] pos)
    {
        var brush = Brush(_ds);
        if (brush is null) return;
        var ids = font.Face.GetGlyphIndices(cps);
        var tf = font.Typeface;
        var start = 0;
        while (start < cps.Length)
        {
            // a run of glyphs of one face: the label's, or the fallback of a missing character
            var face = ids[start] != 0 ? font.Face : Win2DFonts.Fallback(tf.Family, tf.Weight, tf.Width, tf.Slant, (int)cps[start]);
            var end = start + 1;
            if (ids[start] != 0)
                while (end < cps.Length && ids[end] != 0) end++;
            if (face is null)
            {
                Approx("a character without a font (notdef drawn)");
                face = font.Face;
            }
            var run = new CanvasGlyph[end - start];
            for (var i = start; i < end; i++)
            {
                var index = ReferenceEquals(face, font.Face) ? ids[i] : face.GetGlyphIndices([cps[i]])[0];
                run[i - start] = new CanvasGlyph
                {
                    Index = index,
                    Advance = i + 1 < end ? pos[i + 1].X - pos[i].X : 0,
                    AscenderOffset = -(pos[i].Y - pos[start].Y),
                };
            }
            DrawGlyphs(font, face, pos[start], run, brush);
            start = end;
        }
    }

    private void DrawGlyphs(Font font, CanvasFontFace face, Vector2 origin, CanvasGlyph[] glyphs, ICanvasBrush brush)
    {
        var s = _ds;
        s.TextAntialiasing = font.Edging == 0 ? CanvasTextAntialiasing.Aliased : CanvasTextAntialiasing.Grayscale;
        var transformed = font.ScaleX != 1 || font.SkewX != 0;
        if (transformed)
            s.Transform = Matrix3x2.CreateTranslation(-origin) * new Matrix3x2(font.ScaleX, 0, font.SkewX, 1, 0, 0) * Matrix3x2.CreateTranslation(origin) * _m;
        switch (_p.Blend)
        {
            case 1: s.Blend = CanvasBlend.Copy; break;
            case 12: s.Blend = CanvasBlend.Add; break;
            default: s.Blend = CanvasBlend.SourceOver; break;
        }
        s.DrawGlyphRun(origin, face, font.Size, glyphs, false, 0, brush);
        if ((font.Flags & 4) != 0)
        {
            // Skia's fake bold (SkScalerContext): the outline is also stroked, width = size * (1/24 at 9 px .. 1/32 at 36 px)
            var t = Math.Clamp((font.Size - 9) / 27, 0, 1);
            var extra = font.Size * (1 / 24f + t * (1 / 32f - 1 / 24f));
            var outline = CanvasGeometry.CreateGlyphRun(s, origin, face, font.Size, glyphs, false, 0,
                CanvasTextMeasuringMode.Natural, CanvasGlyphOrientation.Upright);
            s.DrawGeometry(outline, brush, extra);
            _pending.Add(outline);
        }
        s.Blend = CanvasBlend.SourceOver;
        if (transformed) s.Transform = _m;
    }

    // ------------------------------------------------------------------------------------------ lifetime

    private void DisposeDeviceResources()
    {
        _solid?.Dispose();
        _solid = null;
    }

    public void Dispose()
    {
        foreach (var d in _pending) d.Dispose();
        _pending.Clear();
        foreach (var s in _strokes.Values) s.Dispose();
        _strokes.Clear();
        DisposeDeviceResources();
    }

    /// <summary>Reads a frame's floats in order.</summary>
    private ref struct Reader(ReadOnlySpan<float> data)
    {
        private readonly ReadOnlySpan<float> _data = data;
        private int _pos;

        public readonly bool End => _pos >= _data.Length;

        public readonly int Position => _pos;

        public float F() => _data[_pos++];

        public int Int() => (int)_data[_pos++];

        public bool Bool() => _data[_pos++] != 0;

        public void Skip(int n) => _pos += n;

        public ReadOnlySpan<float> Slice(int n)
        {
            var s = _data.Slice(_pos, n);
            _pos += n;
            return s;
        }

        public Rect Rect()
        {
            float l = F(), t = F(), r = F(), b = F();
            return Sorted(l, t, r, b);
        }

        public Color Color()
        {
            float r = F(), g = F(), b = F(), a = F();
            return Windows.UI.Color.FromArgb((byte)a, (byte)r, (byte)g, (byte)b);
        }

        /// <summary>A Skia 3x3 matrix (scaleX skewX transX skewY scaleY transY persp...) as an affine Matrix3x2.</summary>
        public Matrix3x2 Matrix()
        {
            float sx = F(), kx = F(), tx = F(), ky = F(), sy = F(), ty = F(), p0 = F(), p1 = F(), p2 = F();
            if (p0 != 0 || p1 != 0 || p2 != 1) Approx("perspective matrix (affine part)");
            return new Matrix3x2(sx, ky, kx, sy, tx, ty);
        }

        public string Text()
        {
            var n = Int();
            Span<char> chars = n <= 512 ? stackalloc char[n] : new char[n];
            for (var i = 0; i < n; i++) chars[i] = (char)_data[_pos + i];
            _pos += n;
            return new string(chars);
        }
    }
}
