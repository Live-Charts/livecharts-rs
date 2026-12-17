using SkiaSharp.Recording;

namespace SkiaSharp;

/// <summary>A font style (weight, width, slant).</summary>
public class SKFontStyle : SKObject
{
    public SKFontStyle() : this(SKFontStyleWeight.Normal, SKFontStyleWidth.Normal, SKFontStyleSlant.Upright) { }

    public SKFontStyle(SKFontStyleWeight weight, SKFontStyleWidth width, SKFontStyleSlant slant) : this((int)weight, (int)width, slant) { }

    public SKFontStyle(int weight, int width, SKFontStyleSlant slant)
    {
        Weight = weight;
        Width = width;
        Slant = slant;
    }

    public int Weight { get; }
    public int Width { get; }
    public SKFontStyleSlant Slant { get; }

    public static SKFontStyle Normal { get; } = new();
    public static SKFontStyle Bold { get; } = new(SKFontStyleWeight.Bold, SKFontStyleWidth.Normal, SKFontStyleSlant.Upright);
    public static SKFontStyle Italic { get; } = new(SKFontStyleWeight.Normal, SKFontStyleWidth.Normal, SKFontStyleSlant.Italic);
    public static SKFontStyle BoldItalic { get; } = new(SKFontStyleWeight.Bold, SKFontStyleWidth.Normal, SKFontStyleSlant.Italic);
}

/// <summary>
/// A typeface resolved by the text backend (<see cref="TextBackend"/>). As in SkiaSharp, the same font
/// returns the same instance (SkiaSharp caches its managed wrappers by native handle).
/// </summary>
public class SKTypeface : SKObject
{
    private static readonly Dictionary<int, SKTypeface> s_byId = [];
    private static SKTypeface? s_default;
    private readonly Dictionary<int, ushort> _glyphs = [];

    private SKTypeface(TypefaceData data) => Data = data;

    /// <summary>What the backend resolved, and how (the recorder writes it as a buffer resource).</summary>
    public TypefaceData Data { get; }

    internal static SKTypeface? Wrap(TypefaceData? data)
    {
        if (data is null) return null;
        lock (s_byId)
        {
            if (!s_byId.TryGetValue(data.Id, out var tf)) s_byId[data.Id] = tf = new SKTypeface(data);
            return tf;
        }
    }

    public static SKTypeface Default => s_default ??= Wrap(TextBackend.Current.Default())!;

    public static SKTypeface CreateDefault() => Default;

    public string FamilyName => Data.FamilyName;
    public SKFontStyle FontStyle => new(Data.Weight, Data.Width, (SKFontStyleSlant)Data.Slant);
    public int FontWeight => Data.Weight;
    public int FontWidth => Data.Width;
    public SKFontStyleSlant FontSlant => (SKFontStyleSlant)Data.Slant;
    public bool IsBold => Data.Weight >= (int)SKFontStyleWeight.SemiBold;
    public bool IsItalic => Data.Slant != (int)SKFontStyleSlant.Upright;
    public int UnitsPerEm => TextBackend.Current.UnitsPerEm(Data);

    public static SKTypeface FromFamilyName(string? familyName) => FromFamilyName(familyName, SKFontStyle.Normal);

    public static SKTypeface FromFamilyName(string? familyName, SKFontStyle style) =>
        FromFamilyName(familyName, style.Weight, style.Width, style.Slant);

    public static SKTypeface FromFamilyName(string? familyName, SKFontStyleWeight weight, SKFontStyleWidth width, SKFontStyleSlant slant) =>
        FromFamilyName(familyName, (int)weight, (int)width, slant);

    public static SKTypeface FromFamilyName(string? familyName, int weight, int width, SKFontStyleSlant slant) =>
        Wrap(TextBackend.Current.FromFamilyName(familyName, weight, width, (int)slant))!;

    public ushort GetGlyph(int codepoint)
    {
        lock (_glyphs)
        {
            if (!_glyphs.TryGetValue(codepoint, out var g)) _glyphs[codepoint] = g = TextBackend.Current.GetGlyph(Data, codepoint);
            return g;
        }
    }

    public bool ContainsGlyph(int codepoint) => GetGlyph(codepoint) != 0;

    public override string ToString() => $"{FamilyName} {FontWeight} {FontWidth} {FontSlant}";
}

/// <summary>The font manager (fallback lookups).</summary>
public class SKFontManager : SKObject
{
    public static SKFontManager Default { get; } = new();

    public static SKFontManager CreateDefault() => Default;

    // SkiaSharp returns the family's typeface, or null when the machine does not have it. The oracle has its
    // bundled fonts only: the name resolves as in FromFamilyName, and a caller that checks FamilyName (LiveCharts'
    // theme presets) sees a missing family and falls back, the same on every machine.
    public SKTypeface? MatchFamily(string familyName) => MatchFamily(familyName, SKFontStyle.Normal);

    public SKTypeface? MatchFamily(string familyName, SKFontStyle style) => SKTypeface.FromFamilyName(familyName, style);

    public SKTypeface? MatchCharacter(int character) => MatchCharacter(null, SKFontStyle.Normal, null, character);

    public SKTypeface? MatchCharacter(char character) => MatchCharacter((int)character);

    public SKTypeface? MatchCharacter(string? familyName, int character) => MatchCharacter(familyName, SKFontStyle.Normal, null, character);

    public SKTypeface? MatchCharacter(string? familyName, SKFontStyle style, string[]? bcp47, int character) =>
        MatchCharacter(familyName, style.Weight, style.Width, style.Slant, bcp47, character);

    public SKTypeface? MatchCharacter(string? familyName, SKFontStyleWeight weight, SKFontStyleWidth width, SKFontStyleSlant slant, string[]? bcp47, int character) =>
        MatchCharacter(familyName, (int)weight, (int)width, slant, bcp47, character);

    public SKTypeface? MatchCharacter(string? familyName, int weight, int width, SKFontStyleSlant slant, string[]? bcp47, int character) =>
        SKTypeface.Wrap(TextBackend.Current.MatchCharacter(familyName, weight, width, (int)slant, bcp47, character));
}
