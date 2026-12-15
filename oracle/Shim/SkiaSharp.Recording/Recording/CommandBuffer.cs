using LiveChartsBuffer;

namespace SkiaSharp.Recording;

/// <summary>
/// One frame of drawing commands in the buffer v2 format (spec/BUFFER.md): a growable float32 stream plus
/// the frame's resource tables (shaders, filters, path effects, typefaces, fonts and paths are defined once per
/// frame and referenced by id). <see cref="SKCanvas"/> writes into it; <see cref="Reset"/> starts a new frame.
/// </summary>
public sealed class CommandBuffer
{
    private float[] _data = new float[4096];
    private readonly Dictionary<object, int> _resources = new(ReferenceEqualityComparer.Instance);
    private readonly Dictionary<int, int> _typefaces = [];
    private readonly Dictionary<FontKey, int> _fonts = [];
    private readonly Dictionary<SKPath, (int Id, int Version)> _paths = new(ReferenceEqualityComparer.Instance);
    private int _nextId;
    private PaintState? _lastPaint;

    /// <summary>Number of floats written.</summary>
    public int Count { get; private set; }

    /// <summary>The frame's floats.</summary>
    public ReadOnlySpan<float> Span => _data.AsSpan(0, Count);

    /// <summary>A copy of the frame's floats.</summary>
    public float[] ToArray() => Span.ToArray();

    /// <summary>Clears the buffer and the resource tables and writes <see cref="Op.Begin"/>.</summary>
    public void Reset(int width, int height)
    {
        Count = 0;
        _resources.Clear();
        _typefaces.Clear();
        _fonts.Clear();
        _paths.Clear();
        _nextId = 0;
        _lastPaint = null;
        Add(Op.Begin, BufferFormat.Version, width, height);
    }

    private void Ensure(int n)
    {
        if (Count + n <= _data.Length) return;
        Array.Resize(ref _data, Math.Max(_data.Length * 2, Count + n));
    }

    internal void Add(float v)
    {
        Ensure(1);
        _data[Count++] = v;
    }

    internal void Add(Op op, params ReadOnlySpan<float> args)
    {
        Ensure(1 + args.Length);
        _data[Count++] = (float)op;
        args.CopyTo(_data.AsSpan(Count));
        Count += args.Length;
    }

    internal void AddColor(SKColor c)
    {
        Ensure(4);
        _data[Count++] = c.Red; _data[Count++] = c.Green; _data[Count++] = c.Blue; _data[Count++] = c.Alpha;
    }

    internal void AddText(string text)
    {
        Ensure(1 + text.Length);
        _data[Count++] = text.Length;
        foreach (var ch in text) _data[Count++] = ch;
    }

    // ------------------------------------------------------------------ paint

    /// <summary>The SKPaint fields a draw uses, compared with the last one written.</summary>
    private readonly record struct PaintState(
        SKPaintStyle Style, SKColor Color, float StrokeWidth, SKStrokeCap Cap, SKStrokeJoin Join, float Miter,
        bool Antialias, SKBlendMode Blend, int Shader, int ColorFilter, int ImageFilter, int PathEffect, bool Dither);

    /// <summary>Writes the paint's resources and, when it differs from the last one, an <see cref="Op.Paint"/>.</summary>
    internal void UsePaint(SKPaint paint)
    {
        var state = new PaintState(
            paint.Style, paint.Color, paint.StrokeWidth, paint.StrokeCap, paint.StrokeJoin, paint.StrokeMiter,
            paint.IsAntialias, paint.BlendMode, Shader(paint.Shader), ColorFilter(paint.ColorFilter),
            ImageFilter(paint.ImageFilter), PathEffect(paint.PathEffect), paint.IsDither);
        if (_lastPaint == state) return;
        _lastPaint = state;
        Add((float)Op.Paint);
        Add((float)state.Style);
        AddColor(state.Color);
        Add(state.StrokeWidth); Add((float)state.Cap); Add((float)state.Join); Add(state.Miter);
        Add(state.Antialias ? 1 : 0); Add((float)state.Blend);
        Add(state.Shader); Add(state.ColorFilter); Add(state.ImageFilter); Add(state.PathEffect);
        Add(state.Dither ? 1 : 0);
    }

    private bool TryGet(object o, out int id) => _resources.TryGetValue(o, out id);

    private int NewId(object o) => _resources[o] = _nextId++;

    private int Shader(SKShader? s)
    {
        if (s is null) return -1;
        if (TryGet(s, out var id)) return id;
        id = NewId(s);
        switch (s)
        {
            case LinearGradientShader l:
                Add(Op.LinearGradient, id, l.Start.X, l.Start.Y, l.End.X, l.End.Y, (float)l.Mode);
                AddStops(l.Colors, l.Positions);
                break;
            case RadialGradientShader r:
                Add(Op.RadialGradient, id, r.Center.X, r.Center.Y, r.Radius, (float)r.Mode);
                AddStops(r.Colors, r.Positions);
                break;
            default:
                throw new NotSupportedException(s.GetType().Name);
        }
        return id;
    }

    private void AddStops(SKColor[] colors, float[]? positions)
    {
        Add(colors.Length);
        foreach (var c in colors) AddColor(c);
        Add(positions is null ? 0 : 1);
        if (positions is not null) for (var i = 0; i < colors.Length; i++) Add(i < positions.Length ? positions[i] : 0);
    }

    private int ColorFilter(SKColorFilter? f)
    {
        if (f is null) return -1;
        if (TryGet(f, out var id)) return id;
        var b = (BlendModeColorFilter)f;
        id = NewId(f);
        Add((float)Op.BlendColorFilter); Add(id); AddColor(b.Color); Add((float)b.Mode);
        return id;
    }

    private int ImageFilter(SKImageFilter? f)
    {
        if (f is null) return -1;
        if (TryGet(f, out var id)) return id;
        switch (f)
        {
            case DropShadowImageFilter d:
            {
                var input = ImageFilter(d.Input);
                id = NewId(f);
                Add((float)(d.ShadowOnly ? Op.DropShadowOnlyFilter : Op.DropShadowFilter));
                Add(id); Add(d.Dx); Add(d.Dy); Add(d.SigmaX); Add(d.SigmaY); AddColor(d.Color); Add(input);
                break;
            }
            case BlurImageFilter b:
            {
                var input = ImageFilter(b.Input);
                id = NewId(f);
                Add(Op.BlurFilter, id, b.SigmaX, b.SigmaY, input);
                break;
            }
            case MergeImageFilter m:
            {
                var inputs = m.Filters.Select(ImageFilter).ToArray();
                id = NewId(f);
                Add(Op.MergeFilter, id, inputs.Length);
                foreach (var i in inputs) Add(i);
                break;
            }
            default:
                throw new NotSupportedException(f.GetType().Name);
        }
        return id;
    }

    private int PathEffect(SKPathEffect? e)
    {
        if (e is null) return -1;
        if (TryGet(e, out var id)) return id;
        id = NewId(e);
        switch (e)
        {
            case DashPathEffect d:
                Add(Op.DashEffect, id, d.Intervals.Length);
                foreach (var i in d.Intervals) Add(i);
                Add(d.Phase);
                break;
            case CornerPathEffect c:
                Add(Op.CornerEffect, id, c.Radius);
                break;
            default:
                throw new NotSupportedException(e.GetType().Name);
        }
        return id;
    }

    // ------------------------------------------------------------------ text

    private readonly record struct FontKey(int Typeface, float Size, float ScaleX, float SkewX, SKFontEdging Edging, SKFontHinting Hinting, int Flags);

    private int Typeface(TypefaceData t)
    {
        if (_typefaces.TryGetValue(t.Id, out var id)) return id;
        id = _typefaces[t.Id] = _nextId++;
        // the request (how to obtain the same font) for Skia painters, then the resolved family for browsers
        Add(Op.Typeface, id, t.Origin, t.RequestWeight, t.RequestWidth, t.RequestSlant, t.RequestCodepoint);
        AddText(t.RequestName ?? "");
        Add(t.Weight); Add(t.Width); Add(t.Slant);
        AddText(t.FamilyName);
        return id;
    }

    /// <summary>Writes the font (and its typeface) once per frame; returns its id.</summary>
    internal int Font(SKFont font)
    {
        var d = font.ToData();
        var tf = Typeface(d.Typeface);
        var flags = (d.Subpixel ? FontFlags.Subpixel : 0) | (d.LinearMetrics ? FontFlags.LinearMetrics : 0) |
                    (d.Embolden ? FontFlags.Embolden : 0) | (d.BaselineSnap ? FontFlags.BaselineSnap : 0) |
                    (d.ForceAutoHinting ? FontFlags.ForceAutoHinting : 0) | (d.EmbeddedBitmaps ? FontFlags.EmbeddedBitmaps : 0);
        var key = new FontKey(tf, d.Size, d.ScaleX, d.SkewX, d.Edging, d.Hinting, (int)flags);
        if (_fonts.TryGetValue(key, out var id)) return id;
        id = _fonts[key] = _nextId++;
        Add(Op.Font, id, tf, d.Size, d.ScaleX, d.SkewX, (float)d.Edging, (float)d.Hinting, (float)flags);
        return id;
    }

    // ------------------------------------------------------------------ paths

    /// <summary>Writes the path (once per frame and version); returns its id.</summary>
    internal int Path(SKPath path)
    {
        if (_paths.TryGetValue(path, out var known) && known.Version == path.Version) return known.Id;
        var id = _nextId++;
        _paths[path] = (id, path.Version);
        Add(Op.Path, id, (float)path.FillType, path.Commands.Count);
        Ensure(path.Commands.Count);
        foreach (var f in path.Commands) _data[Count++] = f;
        return id;
    }
}
