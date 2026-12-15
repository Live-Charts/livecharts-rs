using Microsoft.Graphics.Canvas.Text;
using Windows.UI.Text;

namespace LiveChartsRs.Win2D;

/// <summary>
/// Font lookup shared by the text host and the painter, so a label is drawn with the face it was measured with: the
/// system font set (DirectWrite), after any font files the application added (<see cref="AddFontFile"/>).
/// </summary>
public static class Win2DFonts
{
    /// <summary>The family SKTypeface.Default resolves to on Windows.</summary>
    public const string DefaultFamily = "Segoe UI";

    private static readonly object s_lock = new();
    private static readonly List<CanvasFontSet> s_sets = [];
    private static readonly Dictionary<(string, int, int, int), CanvasFontFace?> s_matches = [];
    private static readonly Dictionary<(string, int, int, int, int), CanvasFontFace?> s_fallbacks = [];
    private static CanvasFontSet? s_system;

    /// <summary>
    /// Adds a font file (a .ttf or .otf path), searched before the system fonts: e.g. the oracle's Open Sans, to
    /// draw specs laid out with the oracle's text table with the same glyphs.
    /// </summary>
    public static void AddFontFile(string path)
    {
        var set = new CanvasFontSet(new Uri(Path.GetFullPath(path)));
        lock (s_lock)
        {
            s_sets.Add(set);
            s_matches.Clear();
        }
    }

    internal static FontStyle ToStyle(int slant) => slant switch { 1 => FontStyle.Italic, 2 => FontStyle.Oblique, _ => FontStyle.Normal };

    /// <summary>The face of <paramref name="family"/> nearest to weight (CSS), width (1..9) and slant, or null when the family is not installed.</summary>
    public static CanvasFontFace? Match(string family, int weight, int width, int slant)
    {
        lock (s_lock)
        {
            var key = (family, weight, width, slant);
            if (s_matches.TryGetValue(key, out var known)) return known;
            var w = new FontWeight { Weight = (ushort)Math.Clamp(weight, 1, 999) };
            var stretch = (FontStretch)Math.Clamp(width, 1, 9);
            // each added file is its own set, and a set answers its nearest face even when that is another weight
            // or style: take the nearest over all the added sets
            CanvasFontFace? face = null;
            var best = int.MaxValue;
            foreach (var set in s_sets)
            {
                using var matching = set.GetMatchingFonts(family, w, stretch, ToStyle(slant));
                if (matching.Fonts.Count == 0) continue;
                var candidate = matching.Fonts[0];
                var distance = Math.Abs(candidate.Weight.Weight - w.Weight)
                    + 100 * Math.Abs((int)candidate.Stretch - (int)stretch)
                    + (candidate.Style == ToStyle(slant) ? 0 : 1000);
                if (distance < best)
                {
                    best = distance;
                    face = candidate;
                }
            }
            if (face is null && !string.IsNullOrEmpty(family))
            {
                s_system ??= CanvasFontSet.GetSystemFontSet();
                using var matching = s_system.GetMatchingFonts(family, w, stretch, ToStyle(slant));
                if (matching.Fonts.Count > 0) face = matching.Fonts[0];
            }
            return s_matches[key] = face;
        }
    }

    /// <summary>The face for a family, or the default family's when it is not installed.</summary>
    public static CanvasFontFace MatchOrDefault(string family, int weight, int width, int slant) =>
        Match(family, weight, width, slant) ?? Match(DefaultFamily, weight, width, slant)
        ?? throw new InvalidOperationException($"neither {family} nor {DefaultFamily} is installed");

    /// <summary>A face that has <paramref name="codepoint"/> (DirectWrite's font fallback), or null.</summary>
    public static CanvasFontFace? Fallback(string family, int weight, int width, int slant, int codepoint)
    {
        lock (s_lock)
        {
            var key = (family, weight, width, slant, codepoint);
            if (s_fallbacks.TryGetValue(key, out var known)) return known;
            CanvasFontFace? face = null;
            try
            {
                using var format = new CanvasTextFormat
                {
                    FontFamily = string.IsNullOrEmpty(family) ? DefaultFamily : family,
                    FontWeight = new FontWeight { Weight = (ushort)Math.Clamp(weight, 1, 999) },
                    FontStretch = (FontStretch)Math.Clamp(width, 1, 9),
                    FontStyle = ToStyle(slant),
                };
                var analyzer = new CanvasTextAnalyzer(char.ConvertFromUtf32(codepoint), CanvasTextDirection.LeftToRightThenTopToBottom);
                var fonts = analyzer.GetFonts(format);
                if (fonts.Count > 0 && fonts[0].Value.FontFace.HasCharacter((uint)codepoint)) face = fonts[0].Value.FontFace;
            }
            catch (ArgumentException)
            {
                // not a valid scalar value
            }
            if (s_fallbacks.Count > 4096) s_fallbacks.Clear();
            return s_fallbacks[key] = face;
        }
    }

    /// <summary>The family name of a face (en-us, else the first).</summary>
    public static string FamilyOf(CanvasFontFace face)
    {
        var names = face.FamilyNames;
        if (names.TryGetValue("en-us", out var en)) return en;
        foreach (var n in names.Values) return n;
        return DefaultFamily;
    }
}
