using SkiaSharp.Recording;

namespace SkiaSharp.HarfBuzz;

/// <summary>
/// SkiaSharp.HarfBuzz's shaper: the text backend shapes (HarfBuzz at scale 512, in font units) and this class
/// scales the result with SkiaSharp.HarfBuzz's own float arithmetic, so positions and widths are identical.
/// </summary>
public class SKShaper : IDisposable
{
    internal const int FontSizeScale = 512;

    [ThreadStatic] private static string? t_lastText;
    [ThreadStatic] private static uint[]? t_lastGlyphs;

    public SKShaper(SKTypeface typeface) => Typeface = typeface ?? throw new ArgumentNullException(nameof(typeface));

    public SKTypeface Typeface { get; }

    public void Dispose() { }

    /// <summary>The shaping result: glyph ids (Codepoints), clusters, glyph positions and the advance width.</summary>
    public class Result
    {
        public Result()
        {
            Codepoints = [];
            Clusters = [];
            Points = [];
        }

        public Result(uint[] codepoints, uint[] clusters, SKPoint[] points, float width = 0)
        {
            Codepoints = codepoints;
            Clusters = clusters;
            Points = points;
            Width = width;
        }

        public uint[] Codepoints { get; }
        public uint[] Clusters { get; }
        public SKPoint[] Points { get; }
        public float Width { get; }
    }

    public Result Shape(string text, SKPaint paint) => Shape(text, 0, 0, paint);

    public Result Shape(string text, float xOffset, float yOffset, SKPaint paint)
    {
        if (string.IsNullOrEmpty(text)) return new Result();

        var shaped = TextBackend.Current.Shape(Typeface.Data, text);
        var length = shaped.Codepoints.Length;
        var textSizeY = paint.TextSize / FontSizeScale;
        var textSizeX = textSizeY * paint.TextScaleX;
        var points = new SKPoint[length];
        var startX = xOffset;
        for (var i = 0; i < length; i++)
        {
            points[i] = new SKPoint(xOffset + shaped.XOffsets[i] * textSizeX, yOffset - shaped.YOffsets[i] * textSizeY);
            xOffset += shaped.XAdvances[i] * textSizeX;
            yOffset += shaped.YAdvances[i] * textSizeY;
        }

        t_lastText = text;
        t_lastGlyphs = shaped.Codepoints;
        return new Result((uint[])shaped.Codepoints.Clone(), shaped.Clusters, points, xOffset - startX);
    }

    /// <summary>The text this thread last shaped, when <paramref name="glyphs"/> are its glyphs (a glyph run
    /// built from a shaping result keeps its text, for painters that draw strings).</summary>
    internal static string? TextOf(ushort[] glyphs)
    {
        var last = t_lastGlyphs;
        if (last is null || last.Length != glyphs.Length) return null;
        for (var i = 0; i < glyphs.Length; i++) if ((ushort)last[i] != glyphs[i]) return null;
        return t_lastText;
    }
}
