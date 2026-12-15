namespace SkiaSharp.Recording;

/// <summary>
/// A typeface as the text backend resolved it: the backend's handle plus what a painter needs to get the
/// same font again (<see cref="Origin"/> + the request) and what a browser needs (family and style).
/// </summary>
/// <param name="Id">The backend's handle (stable for the process).</param>
/// <param name="FamilyName">The resolved family name.</param>
/// <param name="Weight">Resolved weight (100..1000).</param>
/// <param name="Width">Resolved width (1..9).</param>
/// <param name="Slant">Resolved slant (SKFontStyleSlant).</param>
/// <param name="Origin">How it was obtained (LiveChartsBuffer.TypefaceOrigin).</param>
/// <param name="RequestName">The family name requested (FromFamilyName / MatchCharacter), or null.</param>
/// <param name="RequestWeight">Requested weight.</param>
/// <param name="RequestWidth">Requested width.</param>
/// <param name="RequestSlant">Requested slant.</param>
/// <param name="RequestCodepoint">The character MatchCharacter was asked for.</param>
public sealed record TypefaceData(
    int Id, string FamilyName, int Weight, int Width, int Slant,
    int Origin, string? RequestName, int RequestWeight, int RequestWidth, int RequestSlant, int RequestCodepoint);

/// <summary>The SKFont properties that change measurements.</summary>
public readonly record struct FontData(
    TypefaceData Typeface, float Size, float ScaleX, float SkewX, SKFontEdging Edging, SKFontHinting Hinting,
    bool Subpixel, bool LinearMetrics, bool Embolden, bool BaselineSnap, bool ForceAutoHinting, bool EmbeddedBitmaps);

/// <summary>
/// HarfBuzz output in font units (the shaper's 512 scale), before SKShaper scales it by the text size,
/// so SKShaper's float arithmetic runs in the shim exactly as in SkiaSharp.HarfBuzz.
/// </summary>
public sealed record ShapeData(uint[] Codepoints, uint[] Clusters, int[] XOffsets, int[] YOffsets, int[] XAdvances, int[] YAdvances);

/// <summary>
/// Everything about fonts the recorded SkiaSharpView needs to lay text out: typeface lookup, glyph coverage,
/// metrics and shaping. In a .NET host this is real SkiaSharp + HarfBuzz (layouts identical to the original);
/// in a browser, canvas measureText.
/// </summary>
public interface ITextBackend
{
    /// <summary>SKTypeface.Default.</summary>
    TypefaceData Default();

    /// <summary>SKTypeface.FromFamilyName(family, weight, width, slant); null when the platform returns null.</summary>
    TypefaceData? FromFamilyName(string? family, int weight, int width, int slant);

    /// <summary>SKFontManager.Default.MatchCharacter(family, weight, width, slant, bcp47, character).</summary>
    TypefaceData? MatchCharacter(string? family, int weight, int width, int slant, string[]? bcp47, int character);

    /// <summary>SKTypeface.GetGlyph(codepoint) (0 = not covered).</summary>
    ushort GetGlyph(TypefaceData typeface, int codepoint);

    /// <summary>SKTypeface.UnitsPerEm.</summary>
    int UnitsPerEm(TypefaceData typeface);

    /// <summary>SKFont.GetFontMetrics: flags + 15 values (see SKFontMetrics' internal constructor).</summary>
    (uint Flags, float[] Values, float Spacing) GetMetrics(FontData font);

    /// <summary>SKFont.MeasureText(text) (advance width).</summary>
    float MeasureText(FontData font, string text);

    /// <summary>SKFont.GetGlyphs(text).</summary>
    ushort[] GetGlyphs(FontData font, string text);

    /// <summary>HarfBuzz shaping of <paramref name="text"/> with the typeface at scale 512 (SKShaper's setup).</summary>
    ShapeData Shape(TypefaceData typeface, string text);
}

/// <summary>The text backend the shim uses; a host sets it before the first chart is created.</summary>
public static class TextBackend
{
    private static ITextBackend? s_current;

    /// <summary>Gets or sets the backend (throws when used before a host set one).</summary>
    public static ITextBackend Current
    {
        get => s_current ?? throw new InvalidOperationException(
            "SkiaSharp.Recording: no text backend. Set SkiaSharp.Recording.TextBackend.Current before creating charts.");
        set => s_current = value;
    }
}
