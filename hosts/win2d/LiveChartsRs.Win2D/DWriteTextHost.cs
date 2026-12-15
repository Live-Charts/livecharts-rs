using LiveChartsRs.Native;
using Microsoft.Graphics.Canvas.Text;

namespace LiveChartsRs.Win2D;

/// <summary>
/// The engine's text measurement on DirectWrite (lvc.h's text host): families and faces from the system font set
/// (and the files added to <see cref="Win2DFonts"/>), metrics from the face, advances shaped by DirectWrite
/// (Win2D's CanvasTextAnalyzer: script runs, clusters, kerning) at 512 px. The painter draws with the same faces, so
/// what is measured is what is drawn.
/// </summary>
public sealed class DWriteTextHost : ITextHost
{
    private const float ShapeSize = 512;
    private readonly Dictionary<(string, int, int, string), int[]> _shapes = [];

    public string DefaultFamily => Win2DFonts.DefaultFamily;

    public bool? HasFamily(string family) => Win2DFonts.Match(family, 400, 5, 0) is not null;

    public bool FontMetrics(string family, int weight, int slant, Span<float> metrics)
    {
        var face = Win2DFonts.MatchOrDefault(family, weight, 5, slant);
        // CanvasFontFace's metrics are in ems; the engine asks at 2048 px
        metrics[0] = face.Ascent * 2048;
        metrics[1] = face.Descent * 2048;
        metrics[2] = face.LineGap * 2048;
        metrics[3] = face.CapHeight * 2048;
        metrics[4] = face.LowercaseLetterHeight * 2048;
        return true;
    }

    public bool Shape(string family, int weight, int slant, string text, Span<int> advances)
    {
        var key = (family, weight, slant, text);
        if (!_shapes.TryGetValue(key, out var known))
        {
            known = ShapeText(Win2DFonts.MatchOrDefault(family, weight, 5, slant), text, advances.Length);
            if (_shapes.Count > 20_000) _shapes.Clear();
            _shapes[key] = known;
        }
        if (known.Length != advances.Length) return false;
        known.CopyTo(advances);
        return true;
    }

    /// <summary>One advance per code point: a cluster's glyph advances go to its first code point.</summary>
    private static int[] ShapeText(CanvasFontFace face, string text, int count)
    {
        var result = new int[count];
        if (text.Length == 0) return result;
        // the code point of each UTF-16 unit
        var cpOf = new int[text.Length];
        for (int i = 0, cp = 0; i < text.Length; i++)
        {
            cpOf[i] = cp;
            if (!(char.IsHighSurrogate(text[i]) && i + 1 < text.Length && char.IsLowSurrogate(text[i + 1]))) cp++;
        }
        var analyzer = new CanvasTextAnalyzer(text, CanvasTextDirection.LeftToRightThenTopToBottom);
        foreach (var run in analyzer.GetScript())
        {
            var range = run.Key;
            var glyphs = analyzer.GetGlyphs(range, face, ShapeSize, false, false, run.Value, "", null!, null!,
                out var clusterMap, out _, out _);
            var sums = new float[glyphs.Length];
            // clusterMap[c] = the first glyph of character c's cluster; the cluster runs to the next first glyph
            for (var c = 0; c < clusterMap.Length; c++)
            {
                var first = clusterMap[c];
                if (c > 0 && clusterMap[c - 1] == first) continue; // the same cluster: its first character owns it
                var next = glyphs.Length;
                for (var k = c + 1; k < clusterMap.Length; k++)
                    if (clusterMap[k] != first) { next = clusterMap[k]; break; }
                var sum = 0f;
                for (var g = first; g < next && g < glyphs.Length; g++) sum += glyphs[g].Advance;
                var cp = cpOf[range.CharacterIndex + c];
                if (cp < count) result[cp] += (int)MathF.Round(sum);
            }
        }
        return result;
    }
}
