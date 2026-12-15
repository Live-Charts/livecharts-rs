using SkiaSharp.Recording;

namespace SkiaSharp;

/// <summary>A font: typeface, size and rendering flags (SkFont). Measurements come from the text backend.</summary>
public class SKFont : SKObject
{
    public SKFont() { }

    public SKFont(SKTypeface? typeface, float size = 12f, float scaleX = 1f, float skewX = 0f)
    {
        Typeface = typeface;
        Size = size;
        ScaleX = scaleX;
        SkewX = skewX;
    }

    /// <summary>The typeface; null means the default one (as in Skia).</summary>
    public SKTypeface? Typeface { get; set; }
    public float Size { get; set; } = 12f;
    public float ScaleX { get; set; } = 1f;
    public float SkewX { get; set; }
    public SKFontEdging Edging { get; set; } = SKFontEdging.Antialias;
    public SKFontHinting Hinting { get; set; } = SKFontHinting.Normal;
    public bool Subpixel { get; set; }
    public bool LinearMetrics { get; set; }
    public bool Embolden { get; set; }
    public bool BaselineSnap { get; set; } = true;
    public bool ForceAutoHinting { get; set; }
    public bool EmbeddedBitmaps { get; set; }

    /// <summary>The measured properties, for the backend and the recorder.</summary>
    internal FontData ToData() => new(
        (Typeface ?? SKTypeface.Default).Data, Size, ScaleX, SkewX, Edging, Hinting,
        Subpixel, LinearMetrics, Embolden, BaselineSnap, ForceAutoHinting, EmbeddedBitmaps);

    internal SKFont Clone() => new(Typeface, Size, ScaleX, SkewX)
    {
        Edging = Edging, Hinting = Hinting, Subpixel = Subpixel, LinearMetrics = LinearMetrics, Embolden = Embolden,
        BaselineSnap = BaselineSnap, ForceAutoHinting = ForceAutoHinting, EmbeddedBitmaps = EmbeddedBitmaps,
    };

    public float Spacing => GetFontMetrics(out _);

    public SKFontMetrics Metrics
    {
        get
        {
            GetFontMetrics(out var m);
            return m;
        }
    }

    public float GetFontMetrics(out SKFontMetrics metrics)
    {
        var (flags, values, spacing) = TextBackend.Current.GetMetrics(ToData());
        metrics = new SKFontMetrics(flags, values);
        return spacing;
    }

    // internal in SkiaSharp 2.88 too (used by the legacy aligned DrawText)
    internal float MeasureText(string text) => string.IsNullOrEmpty(text) ? 0 : TextBackend.Current.MeasureText(ToData(), text);

    internal ushort[] GetGlyphs(string text) => string.IsNullOrEmpty(text) ? [] : TextBackend.Current.GetGlyphs(ToData(), text);

    public ushort GetGlyph(int codepoint) => (Typeface ?? SKTypeface.Default).GetGlyph(codepoint);

    public bool ContainsGlyph(int codepoint) => GetGlyph(codepoint) != 0;
}

/// <summary>
/// Immutable text: either one run of positioned glyphs (SkiaSharpView's shaped labels) or a string laid out
/// with a font (SKTextBlob.Create). The recorder writes both; a glyph run also carries its source text when
/// known, for painters that draw strings instead of glyphs (a browser).
/// </summary>
public class SKTextBlob : SKObject
{
    internal SKTextBlob(SKFont font, ushort[]? glyphs, SKPoint[]? positions, string? text, SKPoint origin)
    {
        Font = font;
        Glyphs = glyphs;
        Positions = positions;
        Text = text;
        Origin = origin;
    }

    internal SKFont Font { get; }
    internal ushort[]? Glyphs { get; }
    internal SKPoint[]? Positions { get; }
    internal string? Text { get; }
    internal SKPoint Origin { get; }

    /// <summary>SKTextBlob.Create: null for empty text (Skia makes no blob without glyphs; SkiaSharp 2.88's
    /// signature is not nullable-annotated).</summary>
    public static SKTextBlob Create(string text, SKFont font, SKPoint origin = default) =>
        string.IsNullOrEmpty(text) ? null! : new SKTextBlob(font.Clone(), null, null, text, origin);
}

/// <summary>Builds text blobs (one positioned run per blob is what SkiaSharpView does).</summary>
public class SKTextBlobBuilder : SKObject
{
    private SKPositionedRunBuffer? _run;

    public SKPositionedRunBuffer AllocatePositionedRun(SKFont font, int count, SKRect? bounds = null) =>
        _run = new SKPositionedRunBuffer(font.Clone(), count);

    public SKTextBlob Build()
    {
        if (_run is null || _run.Glyphs.Length == 0) return null!;
        var blob = new SKTextBlob(_run.Font, _run.Glyphs, _run.Positions, _run.Text, default);
        _run = null;
        return blob;
    }
}

/// <summary>The glyphs and positions of a positioned run.</summary>
public class SKPositionedRunBuffer
{
    internal SKPositionedRunBuffer(SKFont font, int count)
    {
        Font = font;
        Glyphs = new ushort[count];
        Positions = new SKPoint[count];
    }

    internal SKFont Font { get; }
    internal ushort[] Glyphs { get; }
    internal SKPoint[] Positions { get; }
    internal string? Text { get; private set; }

    public int Size => Glyphs.Length;

    public Span<ushort> GetGlyphSpan() => Glyphs;

    public Span<SKPoint> GetPositionSpan() => Positions;

    public void SetGlyphs(ReadOnlySpan<ushort> glyphs)
    {
        glyphs.CopyTo(Glyphs);
        // the source text, when these are the glyphs SKShaper just produced on this thread
        Text = HarfBuzz.SKShaper.TextOf(Glyphs);
    }

    public void SetPositions(ReadOnlySpan<SKPoint> positions) => positions.CopyTo(Positions);
}
