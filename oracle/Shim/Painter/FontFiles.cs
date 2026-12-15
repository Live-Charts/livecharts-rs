using HarfBuzzSharp;
using SkiaSharp;
using SkiaSharp.HarfBuzz;

namespace LiveChartsBuffer.Skia;

/// <summary>
/// The oracle's text source: one family from font files (Open Sans, oracle/fonts), measured with real SkiaSharp and
/// HarfBuzz. It answers the questions a browser's canvas answers to the engines' text backend (the spike's
/// JsTextBackend: a default family, whether a family exists, font metrics at 2048 px, advances per code point at
/// 512 px, a string's width), so the answers depend only on the font files and these library versions, never on
/// the machine's fonts.
/// </summary>
public sealed class FontFiles : IDisposable
{
    /// <summary>The family every text resolves to.</summary>
    public const string Family = "Open Sans";

    private readonly SKTypeface[] _faces = new SKTypeface[4]; // regular, bold, italic, bold italic
    private readonly HarfBuzzSharp.Font?[] _shapers = new HarfBuzzSharp.Font?[4];
    private readonly Dictionary<(int Face, string Text), int> _widths = [];

    public FontFiles(string directory)
    {
        string[] files = ["OpenSans-Regular.ttf", "OpenSans-Bold.ttf", "OpenSans-Italic.ttf", "OpenSans-BoldItalic.ttf"];
        for (var i = 0; i < files.Length; i++)
        {
            var path = Path.Combine(directory, files[i]);
            _faces[i] = SKTypeface.FromFile(path) ?? throw new FileNotFoundException("font file missing or unreadable", path);
        }
    }

    private static int Face(int weight, int slant) => (weight >= 600 ? 1 : 0) + (slant != 0 ? 2 : 0);

    /// <summary>The typeface for a style (the painter draws with it).</summary>
    public SKTypeface Typeface(int weight, int slant) => _faces[Face(weight, slant)];

    /// <summary>Whether <paramref name="family"/> is this source's family (case-insensitive, as CSS).</summary>
    public static bool HasFamily(string family) => string.Equals(family, Family, StringComparison.OrdinalIgnoreCase);

    /// <summary>[ascent, descent, leading, capHeight, xHeight] at 2048 px, positive.</summary>
    public float[] Metrics(int weight, int slant)
    {
        using var font = new SKFont(Typeface(weight, slant), 2048);
        font.GetFontMetrics(out var m);
        return [-m.Ascent, m.Descent, m.Leading, m.CapHeight, m.XHeight];
    }

    /// <summary>
    /// Advances per code point at 512 px (HarfBuzz's scale in SKShaper), as the browser backend computes them: each
    /// code point's own advance plus the kerning of the pair it starts (width(ab) - width(a) - width(b)). One
    /// advance per code point, so ligatures never change the glyph count.
    /// </summary>
    public int[] Shape(int weight, int slant, string text)
    {
        var face = Face(weight, slant);
        var cps = new List<string>(text.Length);
        foreach (var rune in text.EnumerateRunes()) cps.Add(rune.ToString());
        var result = new int[cps.Count];
        for (var i = 0; i < cps.Count; i++)
        {
            var a = Width(face, cps[i]);
            if (i + 1 < cps.Count) a += Width(face, cps[i] + cps[i + 1]) - a - Width(face, cps[i + 1]);
            result[i] = a;
        }
        return result;
    }

    /// <summary>SKFont.MeasureText of the whole string at a size (the legacy DrawText path).</summary>
    public float Measure(int weight, int slant, float size, string text)
    {
        using var font = new SKFont(Typeface(weight, slant), size);
        var glyphs = new ushort[font.CountGlyphs(text)];
        font.GetGlyphs(text, glyphs);
        return font.MeasureText(glyphs);
    }

    private int Width(int face, string s)
    {
        if (_widths.TryGetValue((face, s), out var w)) return w;
        var hb = _shapers[face] ??= Shaper(_faces[face]);
        using var buffer = new HarfBuzzSharp.Buffer();
        buffer.AddUtf8(s);
        buffer.GuessSegmentProperties();
        hb.Shape(buffer);
        w = 0;
        foreach (var p in buffer.GlyphPositions) w += p.XAdvance;
        return _widths[(face, s)] = w;
    }

    /// <summary>SKShaper's setup: a HarfBuzz font from the typeface's data, scale 512, OpenType functions.</summary>
    private static HarfBuzzSharp.Font Shaper(SKTypeface typeface)
    {
        using var blob = typeface.OpenStream(out var index).ToHarfBuzzBlob();
        using var face = new Face(blob, index) { Index = index, UnitsPerEm = typeface.UnitsPerEm };
        var font = new HarfBuzzSharp.Font(face);
        font.SetScale(512, 512);
        font.SetFunctionsOpenType();
        return font;
    }

    public void Dispose()
    {
        foreach (var s in _shapers) s?.Dispose();
        foreach (var f in _faces) f?.Dispose();
    }
}
