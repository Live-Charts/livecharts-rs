using System.Globalization;
using System.Text;
using System.Text.Json;
using LiveChartsCore.Drawing;
using SkiaSharp;

namespace Oracle;

/// <summary>
/// The tight-bounds conformance table: SVG path data, parsed by the recording shim's <c>SKPath.ParseSvgPathData</c>
/// (SkParsePath, with the SVG arcs as conics), and the bounds its <c>SKPath.GetTightBounds</c> gives (SkPathOps'
/// TightBounds, PathOpsBounds.cs). LiveCharts fits an SVG path geometry to its box with these bounds (Svg.Draw), so an
/// engine must give the same four floats, bit for bit (the Rust check: crates/conformance/src/tightbounds.rs).
///
/// The paths: every SVG path of the corpus's specs, LiveCharts' SVGPoints, hand-written cases for the parser and the
/// edge builder's branches, and random paths from a seeded generator (the same paths on every run and machine).
///
/// One row per line, tab-separated: the path data (escaped: \\ \t \n \r), then "invalid" (ParseSvgPathData returns
/// null), or "true" / "false" (what GetTightBounds returns) and the left, top, right and bottom bounds as the hex bits
/// of their floats, then the same four as round-trip text (for reading only).
/// </summary>
public static class TightBoundsTable
{
    private static readonly CultureInfo s_inv = CultureInfo.InvariantCulture;

    // the parser's and the edge builder's branches: commands, implicit repeats, number forms, arcs, degenerate and
    // reducible curves, chops at max curvature, cubic loops, cusps and inflections, opposite lines, errors
    private static readonly string[] s_cases =
    [
        "", " ", "M0 0", "M10 10Z", "M0 0L10 0", "M0,0 L10,10 L20,0 Z", "m10 10 l5 5 h10 v-10 z", "M1 2 3 4 5 6",
        "M0 0H10V10H0Z", "M0 0 10 0 10 10z m 20 20 5 5", "M0 0C10 -10 20 10 30 0", "M0 0c10-10 20 10 30 0s20 10 30 0",
        "M0 0C0 0 0 0 0 0", "M0 0C1 1 2 2 3 3", "M0 0C10 0 20 0 30 0", "M0 0C30 0 -10 0 20 0", "M0 0Q10 20 20 0",
        "M0 0q10 20 20 0t20 0", "M0 0Q10 0 20 0", "M0 0Q20 0 10 0", "M0 0Q-10 10 0 20", "M0 0Q50 50 0 1",
        "M0 0T10 10", "M0 0S10 10 20 0", "M0 0C10 10 20 -10 30 0 S 50 10 60 0", "M0 0Q 10 10 20 0 T 40 0 T 60 0",
        "M10 0A10 10 0 0 1 -10 0", "M10 0A10 10 0 1 1 -10 0", "M10 0A10 10 0 0 0 -10 0", "M10 0A10 10 0 1 0 -10 0",
        "M0 0A5 10 30 0 1 20 20", "M0 0A5 10 30 1 0 20 20", "M0 0A1 1 0 0 1 100 0", "M0 0A0 10 0 0 1 10 10",
        "M0 0A10 0 0 0 1 10 10", "M0 0A10 10 0 0 1 0 0", "M0 0a10 10 0 1 1 20 0a10 10 0 1 1 -20 0z",
        "M0 0A10 10 45 1 1 7.07 7.07", "M0 0A10,10,0,1,0,20,0", "M0 0A10 10 0 1020 0", "M0 0A10 10 0 2 0 20 0",
        "M12,2A10,10,0,1,0,22,12,10,10,0,0,0,12,2Z", "M0 0A-10 -10 0 0 1 20 0", "M0 0A10 10 -720 0 1 20 5",
        "M100 100A50 50 0 0 1 200 100A50 50 0 0 1 100 100", "M0 0A10 10 0 0 1 10 10A10 10 0 0 1 20 20",
        "M.5.5L1.5-1.5", "M-.5-.5l.5e1 1E-1", "M1e2 1e+2L1e-2 -1e-2", "M1e 1", "M1.2.3.4", "M+1+2L+3-4", "M1-2-3-4",
        "M0 0L1", "M0 0L", "M", "L10 10", "10 10", "M0 0 X 10", "M0 0Z L10 10", "M0 0 Z m 10 10 l 5 0",
        "M0 0\tL10\n10\rL20,,20", "M 0 0 , L 10 10", "M0 0~10 10 20 20", "M0 0LNaN 0", "M0 0L1e39 0", "M0 0L-1e39 0",
        "M0 0L1e-50 0", "M0 0C1e-8 1e-8 2e-8 -1e-8 3e-8 0", "M0 0L10 0L0 0", "M0 0L10 0L0 0L10 0",
        "M0 0L10 0 0 0Z", "M0 0L10 10L10 10L20 0", "M0 0L0.00000001 0L10 0", "M0 0C10 10 0 10 10 0",
        "M0 0C30 30 -20 30 10 0", "M0 0C100 0 0 100 100 100", "M0 0C100 100 0 100 100 0", "M0 0C10 20 -10 20 0 0",
        "M0 0C10 10 10 10 0 0", "M0 0C0 10 10 10 10 0", "M0 0C-5 10 15 10 10 0", "M0 0C20 0 -10 10 10 10",
        "M10 10C0 0 20 0 10 10Z", "M0 0C1 2 3 4 0 0", "M0 0C10 0 10 10 0 10C-10 10 -10 0 0 0Z",
        "M0 0Q10 10 0 20Q-10 10 0 0", "M0 0Q100 1 0 2", "M0 0Q1 100 2 0", "M3 3Q3 3 3 3", "M0 0Q5 5 10 10",
        "M0 0A1 1 0 0 1 2 0L2 0", "M0 0A100 50 10 0 1 50 50 A100 50 10 1 1 -50 -50", "M0 0A3 3 0 1 1 0 0.0001",
        "M-0 -0L-0 1", "M0 -0 L 1 1", "M5 5", "M5 5M10 10", "M5 5M10 10L20 20", "M0 0L10 10M20 20",
        "M0 0L10 10ZM0 0L-10 10Z", "M0 0l10 10zl10 -10z", "M1 1C1 1 1 1 2 2", "M0 0C0 0 10 10 10 10",
        "M0 0C10 0 10 0 10 10", "M0 0C5 -5 5 5 10 0", "M0 0C3 -1 7 1 10 0", "M0 0c.5 0 .5 1 1 1",
        "M174,5248.219 C172.895,5248.219 172,5247.324 172,5246.219",
    ];

    public static List<string> Rows(string corpus)
    {
        var paths = new List<string>();
        var seen = new HashSet<string>(StringComparer.Ordinal);
        void Add(string p)
        {
            if (seen.Add(p)) paths.Add(p);
        }

        // every SVG path of the corpus's specs (the string values of the keys that take one)
        foreach (var file in Directory.GetFiles(corpus, "*.json", SearchOption.AllDirectories).OrderBy(f => f, StringComparer.Ordinal))
        {
            using var doc = JsonDocument.Parse(File.ReadAllText(file));
            Scan(doc.RootElement, null, Add);
        }
        foreach (var p in new[]
                 {
                     SVGPoints.Diamond, SVGPoints.Gem, SVGPoints.Star, SVGPoints.Heart, SVGPoints.Pin, SVGPoints.Square,
                     SVGPoints.Circle, SVGPoints.Pentagon, SVGPoints.Cross, SVGPoints.Check,
                 })
            Add(p);
        foreach (var p in s_cases) Add(p);
        foreach (var p in RandomPaths(1500)) Add(p);

        var rows = new List<string>
        {
            "# The tight-bounds conformance table (generated by `oracle tightbounds`, do not edit): SVG path data, parsed by",
            "# SKPath.ParseSvgPathData and measured by SKPath.GetTightBounds (SkPathOps' TightBounds) in the recording shim.",
            "# path\tresult (invalid, or what GetTightBounds returns)\tleft top right bottom (float bits)\tthe same as text",
        };
        foreach (var p in paths)
        {
            var path = SKPath.ParseSvgPathData(p);
            if (path is null)
            {
                rows.Add($"{Escape(p)}\tinvalid");
                continue;
            }
            var ok = path.GetTightBounds(out var r);
            float[] v = [r.Left, r.Top, r.Right, r.Bottom];
            rows.Add($"{Escape(p)}\t{(ok ? "true" : "false")}\t" +
                     string.Join(' ', v.Select(x => BitConverter.SingleToUInt32Bits(x).ToString("x8", s_inv))) + "\t" +
                     string.Join(' ', v.Select(x => x.ToString("R", s_inv))));
        }
        return rows;
    }

    private static readonly HashSet<string> s_pathKeys = ["svgPath", "geometrySvg", "path", "geometry"];

    private static void Scan(JsonElement e, string? key, Action<string> add)
    {
        switch (e.ValueKind)
        {
            case JsonValueKind.Object:
                foreach (var p in e.EnumerateObject()) Scan(p.Value, p.Name, add);
                break;
            case JsonValueKind.Array:
                foreach (var x in e.EnumerateArray()) Scan(x, key, add);
                break;
            case JsonValueKind.String when key is not null && s_pathKeys.Contains(key):
                var s = e.GetString()!;
                if (s.Length > 0 && SKPath.ParseSvgPathData(s) is not null) add(s);
                break;
        }
    }

    /// <summary>Random path data from a seeded System.Random (its seeded sequence is the same on every platform).</summary>
    private static IEnumerable<string> RandomPaths(int count)
    {
        var rnd = new Random(20261215);
        const string commands = "MmLlHhVvCcSsQqTtAaZz";
        string Num()
        {
            var scale = rnd.Next(4) switch { 0 => 1.0, 1 => 10.0, 2 => 100.0, _ => 0.01 };
            var v = (rnd.NextDouble() * 2 - 1) * scale;
            return rnd.Next(5) switch
            {
                0 => Math.Round(v).ToString(s_inv),
                1 => v.ToString("0.###", s_inv),
                2 => v.ToString("0.#####", s_inv),
                3 => v.ToString("R", s_inv),
                _ => v.ToString("0.##E+0", s_inv),
            };
        }
        string Sep() => rnd.Next(6) switch { 0 => ",", 1 => "", 2 => " , ", _ => " " };
        for (var n = 0; n < count; n++)
        {
            var sb = new StringBuilder();
            sb.Append(rnd.Next(2) == 0 ? 'M' : 'm').Append(Num()).Append(' ').Append(Num());
            var segments = 1 + rnd.Next(6);
            for (var s = 0; s < segments; s++)
            {
                var c = commands[rnd.Next(commands.Length)];
                sb.Append(rnd.Next(3) == 0 ? " " : "").Append(c);
                var args = char.ToUpperInvariant(c) switch
                {
                    'M' or 'L' or 'T' => 2, 'H' or 'V' => 1, 'C' => 6, 'S' or 'Q' => 4, 'A' => 7, _ => 0,
                };
                for (var a = 0; a < args; a++)
                {
                    if (a > 0) sb.Append(Sep());
                    // an arc's flags are 0 or 1, and its radii and rotation are often round
                    if (char.ToUpperInvariant(c) == 'A' && a is 3 or 4) sb.Append(rnd.Next(2));
                    else if (char.ToUpperInvariant(c) == 'A' && a == 2) sb.Append(rnd.Next(3) switch { 0 => "0", 1 => "45", _ => Num() });
                    else sb.Append(Num());
                }
            }
            yield return sb.ToString();
        }
    }

    private static string Escape(string s)
    {
        var sb = new StringBuilder(s.Length);
        foreach (var c in s)
            sb.Append(c switch { '\\' => "\\\\", '\t' => "\\t", '\n' => "\\n", '\r' => "\\r", _ => c.ToString() });
        return sb.ToString();
    }
}
