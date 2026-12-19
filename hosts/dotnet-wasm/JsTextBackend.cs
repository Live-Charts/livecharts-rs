using System.Runtime.InteropServices;
using SkiaSharp.Recording;

namespace LiveChartsWasm;

/// <summary>
/// The recorder's text backend in the wasm build: the page answers the text questions through the "lvcjs" imports,
/// the same four functions the Rust wasm build imports (crates/livecharts-wasm, page::PageHost). Same semantics as
/// the oracle's TableTextBackend (oracle/Oracle/TableTextBackend.cs), which answers them from the recorded table:
/// glyph id = code point, one glyph per code point, advances at 512 px (SKShaper's scale), metrics at 2048 px scaled
/// to the size, weights and widths resolve to what was asked.
/// </summary>
public sealed unsafe class JsTextBackend : ITextBackend
{
    private const float MetricsSize = 2048;
    private const float ShapeSize = 512;

    // LiveChartsBuffer.TypefaceOrigin (BUFFER.md, Typeface op)
    private const int OriginDefault = 0, OriginFamilyName = 1;

    private readonly List<TypefaceData> _typefaces = [];
    private readonly Dictionary<(string Family, int Weight, int Width, int Slant), TypefaceData> _byStyle = [];
    private readonly Dictionary<int, float[]> _metrics = [];
    private readonly Dictionary<(int Typeface, string Text), ShapeData> _shapes = [];
    private readonly Dictionary<string, bool> _families = [];
    private TypefaceData? _default;

    private TypefaceData Typeface(string family, int weight, int width, int slant, int origin, string? request)
    {
        if (_byStyle.TryGetValue((family, weight, width, slant), out var known)) return known;
        var data = new TypefaceData(_typefaces.Count, family, weight, width, slant, origin, request, weight, width, slant, 0);
        _typefaces.Add(data);
        _byStyle[(family, weight, width, slant)] = data;
        return data;
    }

    public TypefaceData Default() =>
        _default ??= Typeface(Page.DefaultFamily(), 400, 5, 0, OriginDefault, null);

    /// <summary>A family the page has; otherwise the default family with the requested style (as Skia does).</summary>
    public TypefaceData? FromFamilyName(string? family, int weight, int width, int slant)
    {
        var resolved = string.IsNullOrEmpty(family) || !HasFamily(family) ? Default().FamilyName : family;
        return Typeface(resolved, weight, width, slant, OriginFamilyName, family);
    }

    private bool HasFamily(string family)
    {
        if (_families.TryGetValue(family, out var has)) return has;
        return _families[family] = Page.HasFamily(family);
    }

    /// <summary>Never needed: every character is covered.</summary>
    public TypefaceData? MatchCharacter(string? family, int weight, int width, int slant, string[]? bcp47, int character) => null;

    public ushort GetGlyph(TypefaceData typeface, int codepoint) => Glyph(codepoint);

    private static ushort Glyph(int codepoint) => codepoint == 0 ? (ushort)0 : (ushort)Math.Max(1, codepoint & 0xFFFF);

    public int UnitsPerEm(TypefaceData typeface) => 2048;

    private float[] Metrics(TypefaceData t)
    {
        if (_metrics.TryGetValue(t.Id, out var m)) return m;
        return _metrics[t.Id] = Page.Metrics(t.FamilyName, t.Weight, t.Slant);
    }

    public (uint Flags, float[] Values, float Spacing) GetMetrics(FontData font)
    {
        var m = Metrics(font.Typeface);
        float At(float v) => (float)((double)v * font.Size / MetricsSize);
        float ascent = -At(m[0]), descent = At(m[1]), leading = At(m[2]), cap = At(m[3]), x = At(m[4]);
        float[] values = [ascent, ascent, descent, descent, leading, 0, 0, 0, 0, x, cap, 0, 0, 0, 0];
        return (0, values, descent - ascent + leading);
    }

    /// <summary>The shaped advances (at 512 px) scaled to the font's size: the page has no separate measure.</summary>
    public float MeasureText(FontData font, string text)
    {
        var shape = Shape(font.Typeface, text);
        long sum = 0;
        foreach (var a in shape.XAdvances) sum += a;
        return sum * (font.Size * font.ScaleX / ShapeSize);
    }

    public ushort[] GetGlyphs(FontData font, string text)
    {
        var glyphs = new List<ushort>(text.Length);
        foreach (var rune in text.EnumerateRunes()) glyphs.Add(Glyph(rune.Value));
        return [.. glyphs];
    }

    /// <summary>One glyph per code point with the page's advances, clusters as UTF-8 offsets (HarfBuzz's).</summary>
    public ShapeData Shape(TypefaceData typeface, string text)
    {
        if (_shapes.TryGetValue((typeface.Id, text), out var known)) return known;
        var advances = Page.Shape(typeface.FamilyName, typeface.Weight, typeface.Slant, text);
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

/// <summary>The page's functions, the Rust wasm build's "lvcjs" imports: linked directly (DirectPInvoke) to the
/// Emscripten JS library lvcjs.lib.js, which forwards them to <c>Module.lvcjs</c>.</summary>
internal static unsafe partial class Page
{
    public static string DefaultFamily()
    {
        var buffer = stackalloc char[256];
        var n = lvc_js_default_family(buffer, 256);
        return new string(buffer, 0, Math.Clamp(n, 0, 256));
    }

    public static bool HasFamily(string family)
    {
        fixed (char* f = family) return lvc_js_has_family(f, family.Length) != 0;
    }

    public static float[] Metrics(string family, int weight, int slant)
    {
        var m = new float[5];
        fixed (char* f = family)
        fixed (float* p = m)
            lvc_js_font_metrics(f, family.Length, weight, slant, p);
        return m;
    }

    public static int[] Shape(string family, int weight, int slant, string text)
    {
        var advances = new int[text.Length];
        int n;
        fixed (char* f = family)
        fixed (char* t = text)
        fixed (int* a = advances)
            n = lvc_js_shape(f, family.Length, weight, slant, t, text.Length, a, advances.Length);
        return n == advances.Length ? advances : advances[..Math.Clamp(n, 0, advances.Length)];
    }

    [DllImport("lvcjs", EntryPoint = "lvc_js_default_family")]
    private static extern int lvc_js_default_family(char* buffer, int capacity);

    [DllImport("lvcjs", EntryPoint = "lvc_js_font_metrics")]
    private static extern void lvc_js_font_metrics(char* family, int length, int weight, int slant, float* output);

    [DllImport("lvcjs", EntryPoint = "lvc_js_shape")]
    private static extern int lvc_js_shape(char* family, int length, int weight, int slant, char* text, int textLength, int* advances, int capacity);

    [DllImport("lvcjs", EntryPoint = "lvc_js_has_family")]
    private static extern int lvc_js_has_family(char* family, int length);
}
