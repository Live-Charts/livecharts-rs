using SkiaSharp;
using SkiaSharp.Recording;

namespace Oracle;

/// <summary>
/// The recorder's text backend in the oracle: the spike's browser backend (LvcEngine/JsTextBackend) with its five
/// page imports answered by a <see cref="TextTable"/> instead of a browser. Same semantics, which the Rust engine
/// ports (crates/livecharts-core/src/text.rs): glyph id = code point, one glyph per code point, advances at 512 px
/// (SKShaper's scale), metrics at 2048 px scaled to the size, weights and widths resolve to what was asked.
/// </summary>
public sealed class TableTextBackend : ITextBackend
{
    private const float MetricsSize = 2048;

    // LiveChartsBuffer.TypefaceOrigin (BUFFER.md, Typeface op); the enum is linked into two assemblies here
    private const int OriginDefault = 0, OriginFamilyName = 1;

    private readonly List<TypefaceData> _typefaces = [];
    private readonly Dictionary<(string Family, int Weight, int Width, int Slant), TypefaceData> _byStyle = [];
    private readonly Dictionary<int, float[]> _metrics = [];
    private readonly Dictionary<(int Typeface, string Text), ShapeData> _shapes = [];
    private TypefaceData? _default;

    /// <summary>Where the answers come from; can be replaced between runs (the backend keeps its caches, as a page
    /// keeps its measurements: the answers are the same).</summary>
    public TextTable Table { get; set; }

    public TableTextBackend(TextTable table) => Table = table;

    private TypefaceData Typeface(string family, int weight, int width, int slant, int origin, string? request)
    {
        if (_byStyle.TryGetValue((family, weight, width, slant), out var known)) return known;
        var data = new TypefaceData(_typefaces.Count, family, weight, width, slant, origin, request, weight, width, slant, 0);
        _typefaces.Add(data);
        _byStyle[(family, weight, width, slant)] = data;
        return data;
    }

    public TypefaceData Default() =>
        _default ??= Typeface(Table.DefaultFamily(), 400, 5, 0, OriginDefault, null);

    /// <summary>A family the table has; otherwise the default family with the requested style (as Skia does).</summary>
    public TypefaceData? FromFamilyName(string? family, int weight, int width, int slant)
    {
        var resolved = string.IsNullOrEmpty(family) || !Table.HasFamily(family) ? Default().FamilyName : family;
        return Typeface(resolved, weight, width, slant, OriginFamilyName, family);
    }

    /// <summary>Never needed: every character is covered.</summary>
    public TypefaceData? MatchCharacter(string? family, int weight, int width, int slant, string[]? bcp47, int character) => null;

    public ushort GetGlyph(TypefaceData typeface, int codepoint) => Glyph(codepoint);

    private static ushort Glyph(int codepoint) => codepoint == 0 ? (ushort)0 : (ushort)Math.Max(1, codepoint & 0xFFFF);

    public int UnitsPerEm(TypefaceData typeface) => 2048;

    private float[] Metrics(TypefaceData t)
    {
        if (_metrics.TryGetValue(t.Id, out var m)) return m;
        return _metrics[t.Id] = Table.Metrics(t.FamilyName, t.Weight, t.Slant);
    }

    public (uint Flags, float[] Values, float Spacing) GetMetrics(FontData font)
    {
        var m = Metrics(font.Typeface);
        float At(float v) => (float)((double)v * font.Size / MetricsSize);
        float ascent = -At(m[0]), descent = At(m[1]), leading = At(m[2]), cap = At(m[3]), x = At(m[4]);
        float[] values = [ascent, ascent, descent, descent, leading, 0, 0, 0, 0, x, cap, 0, 0, 0, 0];
        return (0, values, descent - ascent + leading);
    }

    public float MeasureText(FontData font, string text) =>
        Table.Measure(font.Typeface.FamilyName, font.Typeface.Weight, font.Typeface.Slant, font.Size * font.ScaleX, text);

    public ushort[] GetGlyphs(FontData font, string text)
    {
        var glyphs = new List<ushort>(text.Length);
        foreach (var rune in text.EnumerateRunes()) glyphs.Add(Glyph(rune.Value));
        return [.. glyphs];
    }

    /// <summary>One glyph per code point with the table's advances, clusters as UTF-8 offsets (HarfBuzz's).</summary>
    public ShapeData Shape(TypefaceData typeface, string text)
    {
        if (_shapes.TryGetValue((typeface.Id, text), out var known)) return known;
        var advances = Table.Shape(typeface.FamilyName, typeface.Weight, typeface.Slant, text);
        var n = Math.Min(advances.Length, text.Length);
        var data = new ShapeData(new uint[n], new uint[n], new int[n], new int[n], new int[n], new int[n]);
        var i = 0;
        var utf8 = 0;
        foreach (var rune in text.EnumerateRunes())
        {
            if (i == n) break;
            data.Codepoints[i] = Glyph(rune.Value);
            data.Clusters[i] = (uint)utf8;
            data.XAdvances[i] = advances[i];
            utf8 += rune.Utf8SequenceLength;
            i++;
        }
        if (_shapes.Count > 20_000) _shapes.Clear();
        return _shapes[(typeface.Id, text)] = data;
    }
}
