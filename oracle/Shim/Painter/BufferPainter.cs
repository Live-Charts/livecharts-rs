using LiveChartsBuffer;
using SkiaSharp;

namespace LiveChartsBuffer.Skia;

/// <summary>
/// Replays a buffer v2 frame (spec/BUFFER.md) on a real SKCanvas. Every op maps to the SkiaSharp call the
/// recorded SkiaSharpView made, with the same arguments, so the output is Skia's own rendering of that call:
/// resources are rebuilt with the same factory calls, typefaces are obtained the way the recorder's text backend
/// obtained them, paths replay their SkiaSharp calls.
/// </summary>
public sealed class BufferPainter
{
    private readonly Dictionary<int, object?> _resources = [];
    private readonly SKPaint _paint = new();

    /// <summary>
    /// Resolves the typeface of a <c>Typeface</c> op (family, weight, width, slant) instead of the platform's font
    /// manager; null = the recorded origin (default, by family name, by character). The oracle paints with the font
    /// files its text measurements came from.
    /// </summary>
    public Func<string, SKFontStyle, SKTypeface?>? ResolveTypeface { get; set; }

    /// <summary>
    /// The frames' glyph ids are code points (a text backend without glyph tables, as the browser's), not glyph ids
    /// of the typeface: each is mapped through the font's typeface before drawing.
    /// </summary>
    public bool GlyphsAreCodePoints { get; set; }

    /// <summary>Paints <paramref name="buffer"/> (one frame) on <paramref name="canvas"/>.</summary>
    public void Paint(SKCanvas canvas, ReadOnlySpan<float> buffer)
    {
        _resources.Clear();
        _paint.Reset();
        var r = new Reader(buffer);
        while (!r.End)
        {
            var op = (Op)r.Int();
            switch (op)
            {
                case Op.Begin:
                {
                    var version = r.Int();
                    if (version != BufferFormat.Version) throw new InvalidDataException($"buffer version {version}, expected {BufferFormat.Version}");
                    r.Skip(2);
                    break;
                }
                case Op.Save: canvas.Save(); break;
                case Op.Restore: canvas.Restore(); break;
                case Op.RestoreToCount: canvas.RestoreToCount(r.Int()); break;
                case Op.Translate: canvas.Translate(r.F(), r.F()); break;
                case Op.Scale: canvas.Scale(r.F(), r.F()); break;
                case Op.RotateDegrees: canvas.RotateDegrees(r.F()); break;
                case Op.Skew: canvas.Skew(r.F(), r.F()); break;
                case Op.Concat:
                {
                    var m = r.Matrix();
                    canvas.Concat(ref m);
                    break;
                }
                case Op.SetMatrix: canvas.SetMatrix(r.Matrix()); break;
                case Op.ClipRect: canvas.ClipRect(r.Rect(), (SKClipOperation)r.Int(), r.Bool()); break;
                case Op.ClipPath: canvas.ClipPath(Get<SKPath>(r.Int()), (SKClipOperation)r.Int(), r.Bool()); break;
                case Op.Clear: canvas.Clear(r.Color()); break;

                case Op.Paint:
                    _paint.Style = (SKPaintStyle)r.Int();
                    _paint.Color = r.Color();
                    _paint.StrokeWidth = r.F();
                    _paint.StrokeCap = (SKStrokeCap)r.Int();
                    _paint.StrokeJoin = (SKStrokeJoin)r.Int();
                    _paint.StrokeMiter = r.F();
                    _paint.IsAntialias = r.Bool();
                    _paint.BlendMode = (SKBlendMode)r.Int();
                    _paint.Shader = Get<SKShader>(r.Int());
                    _paint.ColorFilter = Get<SKColorFilter>(r.Int());
                    _paint.ImageFilter = Get<SKImageFilter>(r.Int());
                    _paint.PathEffect = Get<SKPathEffect>(r.Int());
                    _paint.IsDither = r.Bool();
                    break;

                case Op.LinearGradient:
                {
                    var id = r.Int();
                    var start = new SKPoint(r.F(), r.F());
                    var end = new SKPoint(r.F(), r.F());
                    var mode = (SKShaderTileMode)r.Int();
                    var (colors, pos) = r.Stops();
                    _resources[id] = SKShader.CreateLinearGradient(start, end, colors, pos, mode);
                    break;
                }
                case Op.RadialGradient:
                {
                    var id = r.Int();
                    var center = new SKPoint(r.F(), r.F());
                    var radius = r.F();
                    var mode = (SKShaderTileMode)r.Int();
                    var (colors, pos) = r.Stops();
                    _resources[id] = SKShader.CreateRadialGradient(center, radius, colors, pos, mode);
                    break;
                }
                case Op.BlendColorFilter:
                {
                    var id = r.Int();
                    _resources[id] = SKColorFilter.CreateBlendMode(r.Color(), (SKBlendMode)r.Int());
                    break;
                }
                case Op.DropShadowFilter:
                case Op.DropShadowOnlyFilter:
                {
                    var id = r.Int();
                    float dx = r.F(), dy = r.F(), sx = r.F(), sy = r.F();
                    var color = r.Color();
                    var input = Get<SKImageFilter>(r.Int());
                    _resources[id] = op == Op.DropShadowFilter
                        ? SKImageFilter.CreateDropShadow(dx, dy, sx, sy, color, input)
                        : SKImageFilter.CreateDropShadowOnly(dx, dy, sx, sy, color, input);
                    break;
                }
                case Op.BlurFilter:
                {
                    var id = r.Int();
                    float sx = r.F(), sy = r.F();
                    _resources[id] = SKImageFilter.CreateBlur(sx, sy, Get<SKImageFilter>(r.Int()));
                    break;
                }
                case Op.MergeFilter:
                {
                    var id = r.Int();
                    var n = r.Int();
                    var inputs = new SKImageFilter[n];
                    for (var i = 0; i < n; i++) inputs[i] = Get<SKImageFilter>(r.Int())!;
                    _resources[id] = SKImageFilter.CreateMerge(inputs);
                    break;
                }
                case Op.DashEffect:
                {
                    var id = r.Int();
                    var n = r.Int();
                    var intervals = new float[n];
                    for (var i = 0; i < n; i++) intervals[i] = r.F();
                    _resources[id] = SKPathEffect.CreateDash(intervals, r.F());
                    break;
                }
                case Op.CornerEffect:
                {
                    var id = r.Int();
                    _resources[id] = SKPathEffect.CreateCorner(r.F());
                    break;
                }
                case Op.Typeface:
                {
                    var id = r.Int();
                    var origin = (TypefaceOrigin)r.Int();
                    int weight = r.Int(), width = r.Int(), slant = r.Int(), codepoint = r.Int();
                    var name = r.Text();
                    r.Skip(3); // resolved weight, width, slant
                    r.Text();  // resolved family
                    var style = new SKFontStyle(weight, width, (SKFontStyleSlant)slant);
                    _resources[id] = ResolveTypeface?.Invoke(name, style) ?? origin switch
                    {
                        TypefaceOrigin.Default => SKTypeface.Default,
                        TypefaceOrigin.FamilyName => SKTypeface.FromFamilyName(name, style),
                        _ => SKFontManager.Default.MatchCharacter(name.Length == 0 ? null : name, style, null, codepoint),
                    };
                    break;
                }
                case Op.Font:
                {
                    var id = r.Int();
                    var typeface = Get<SKTypeface>(r.Int());
                    var font = new SKFont(typeface, r.F(), r.F(), r.F())
                    {
                        Edging = (SKFontEdging)r.Int(),
                        Hinting = (SKFontHinting)r.Int(),
                    };
                    var flags = (FontFlags)r.Int();
                    font.Subpixel = flags.HasFlag(FontFlags.Subpixel);
                    font.LinearMetrics = flags.HasFlag(FontFlags.LinearMetrics);
                    font.Embolden = flags.HasFlag(FontFlags.Embolden);
                    font.BaselineSnap = flags.HasFlag(FontFlags.BaselineSnap);
                    font.ForceAutoHinting = flags.HasFlag(FontFlags.ForceAutoHinting);
                    font.EmbeddedBitmaps = flags.HasFlag(FontFlags.EmbeddedBitmaps);
                    _resources[id] = font;
                    break;
                }
                case Op.Path:
                {
                    var id = r.Int();
                    var fill = (SKPathFillType)r.Int();
                    var count = r.Int();
                    var path = ReadPath(buffer.Slice(r.Position, count));
                    path.FillType = fill;
                    r.Skip(count);
                    _resources[id] = path;
                    break;
                }

                case Op.DrawRect: canvas.DrawRect(r.Rect(), _paint); break;
                case Op.DrawRoundRect: canvas.DrawRoundRect(r.Rect(), r.F(), r.F(), _paint); break;
                case Op.DrawOval: canvas.DrawOval(r.Rect(), _paint); break;
                case Op.DrawCircle: canvas.DrawCircle(r.F(), r.F(), r.F(), _paint); break;
                case Op.DrawLine: canvas.DrawLine(r.F(), r.F(), r.F(), r.F(), _paint); break;
                case Op.DrawPath: canvas.DrawPath(Get<SKPath>(r.Int()), _paint); break;
                case Op.DrawPaint: canvas.DrawPaint(_paint); break;
                case Op.DrawPoints:
                {
                    var mode = (SKPointMode)r.Int();
                    var n = r.Int();
                    var pts = new SKPoint[n];
                    for (var i = 0; i < n; i++) pts[i] = new SKPoint(r.F(), r.F());
                    canvas.DrawPoints(mode, pts, _paint);
                    break;
                }
                case Op.DrawTextBlob:
                {
                    float x = r.F(), y = r.F();
                    var font = Get<SKFont>(r.Int())!;
                    var n = r.Int();
                    var glyphs = new ushort[n];
                    for (var i = 0; i < n; i++) glyphs[i] = (ushort)r.Int();
                    var positions = new SKPoint[n];
                    for (var i = 0; i < n; i++) positions[i] = new SKPoint(r.F(), r.F());
                    r.Text();
                    if (GlyphsAreCodePoints && font.Typeface is { } face)
                        for (var i = 0; i < n; i++) glyphs[i] = face.GetGlyph(glyphs[i]);
                    using var builder = new SKTextBlobBuilder();
                    var run = builder.AllocatePositionedRun(font, n);
                    run.SetGlyphs(glyphs);
                    run.SetPositions(positions);
                    using var blob = builder.Build();
                    canvas.DrawText(blob, x, y, _paint);
                    break;
                }
                case Op.DrawText:
                {
                    float x = r.F(), y = r.F();
                    var font = Get<SKFont>(r.Int())!;
                    using var blob = SKTextBlob.Create(r.Text(), font);
                    if (blob is not null) canvas.DrawText(blob, x, y, _paint);
                    break;
                }
                default:
                    throw new InvalidDataException($"unknown op {(int)op} at {r.Position - 1}");
            }
        }
        _paint.Shader = null; _paint.ColorFilter = null; _paint.ImageFilter = null; _paint.PathEffect = null;
        foreach (var o in _resources.Values) if (o is not SKTypeface) (o as IDisposable)?.Dispose(); // typefaces are shared
        _resources.Clear();
    }

    private T? Get<T>(int id) where T : class => id < 0 ? null : (T?)_resources[id];

    /// <summary>Rebuilds a path from its recorded SkiaSharp calls.</summary>
    private static SKPath ReadPath(ReadOnlySpan<float> data)
    {
        var path = new SKPath();
        var r = new Reader(data);
        var first = true;
        while (!r.End)
        {
            var verb = (PathVerb)r.Int();
            switch (verb)
            {
                case PathVerb.MoveTo: path.MoveTo(r.F(), r.F()); break;
                case PathVerb.LineTo: path.LineTo(r.F(), r.F()); break;
                case PathVerb.QuadTo: path.QuadTo(r.F(), r.F(), r.F(), r.F()); break;
                case PathVerb.ConicTo: path.ConicTo(r.F(), r.F(), r.F(), r.F(), r.F()); break;
                case PathVerb.CubicTo: path.CubicTo(r.F(), r.F(), r.F(), r.F(), r.F(), r.F()); break;
                case PathVerb.Close: path.Close(); break;
                case PathVerb.RMoveTo: path.RMoveTo(r.F(), r.F()); break;
                case PathVerb.RLineTo: path.RLineTo(r.F(), r.F()); break;
                case PathVerb.RQuadTo: path.RQuadTo(r.F(), r.F(), r.F(), r.F()); break;
                case PathVerb.RCubicTo: path.RCubicTo(r.F(), r.F(), r.F(), r.F(), r.F(), r.F()); break;
                case PathVerb.ArcToOval: path.ArcTo(r.Rect(), r.F(), r.F(), r.Bool()); break;
                case PathVerb.ArcToTangent: path.ArcTo(r.F(), r.F(), r.F(), r.F(), r.F()); break;
                case PathVerb.ArcToSvg:
                    path.ArcTo(r.F(), r.F(), r.F(), (SKPathArcSize)r.Int(), (SKPathDirection)r.Int(), r.F(), r.F());
                    break;
                case PathVerb.AddCircle: path.AddCircle(r.F(), r.F(), r.F(), (SKPathDirection)r.Int()); break;
                case PathVerb.AddRect: path.AddRect(r.Rect(), (SKPathDirection)r.Int()); break;
                case PathVerb.AddOval: path.AddOval(r.Rect(), (SKPathDirection)r.Int()); break;
                case PathVerb.AddRoundRect: path.AddRoundRect(r.Rect(), r.F(), r.F(), (SKPathDirection)r.Int()); break;
                case PathVerb.AddArc: path.AddArc(r.Rect(), r.F(), r.F()); break;
                case PathVerb.Reset: path.Reset(); break;
                case PathVerb.Svg:
                {
                    var parsed = SKPath.ParseSvgPathData(r.Text());
                    if (first && r.End) { path.Dispose(); return parsed; }
                    path.AddPath(parsed);
                    parsed.Dispose();
                    break;
                }
                default:
                    throw new InvalidDataException($"unknown path verb {(int)verb}");
            }
            first = false;
        }
        return path;
    }

    /// <summary>Reads floats in order.</summary>
    private ref struct Reader(ReadOnlySpan<float> data)
    {
        private readonly ReadOnlySpan<float> _data = data;
        public int Position { get; private set; }
        public readonly bool End => Position >= _data.Length;
        public float F() => _data[Position++];
        public int Int() => (int)_data[Position++];
        public bool Bool() => _data[Position++] != 0;
        public void Skip(int n) => Position += n;
        public SKRect Rect() => new(F(), F(), F(), F());
        public SKColor Color() => new((byte)F(), (byte)F(), (byte)F(), (byte)F());
        public SKMatrix Matrix() => new(F(), F(), F(), F(), F(), F(), F(), F(), F());

        public string Text()
        {
            var n = Int();
            var chars = new char[n];
            for (var i = 0; i < n; i++) chars[i] = (char)Int();
            return new string(chars);
        }

        public (SKColor[] Colors, float[]? Positions) Stops()
        {
            var n = Int();
            var colors = new SKColor[n];
            for (var i = 0; i < n; i++) colors[i] = Color();
            float[]? pos = null;
            if (Bool())
            {
                pos = new float[n];
                for (var i = 0; i < n; i++) pos[i] = F();
            }
            return (colors, pos);
        }
    }
}
