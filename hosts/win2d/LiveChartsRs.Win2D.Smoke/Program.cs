// The Win2D painter, headless: a handful of corpus specs laid out by the native engine (through LiveChartsRs.Native)
// and painted by Win2DBufferPainter on a software (WARP) CanvasDevice, at scale 1 and 2, to PNG files. Checks that
// every frame paints something and that painting is stable (the same frame twice gives the same pixels, a second
// load gives the same buffer). Text: "dwrite" measures with DirectWrite (DWriteTextHost, what the WinUI control
// uses); "table" answers from the oracle's recorded table and draws with the oracle's Open Sans files, so the
// buffers equal the references and the PNGs can be compared with the oracle's SkiaSharp PNGs, pixel by pixel
// (reported, not gated: Direct2D antialiases differently). One engine per process: one text mode per run.
//
//   LiveChartsRs.Win2D.Smoke --text dwrite|table --corpus <dir> --world <world.geojson> --out <dir>
//       [--references <dir>] [--fonts <dir>] [--report <file.md>] [spec ...]
//
// Exit status: 0 when every frame is non-empty and stable (and, with the table, equal to its reference), else 1.
using System.Globalization;
using System.Text;
using LiveChartsRs.Native;
using LiveChartsRs.Native.Conformance;
using LiveChartsRs.Win2D;
using Microsoft.Graphics.Canvas;
using Windows.UI;

namespace LiveChartsRs.Win2D.Smoke;

internal static class Program
{
    private const float Width = 900, Height = 600;

    /// <summary>The default specs: each chart kind, gradients, dashes, shadows (tooltips), SVG paths, a map.</summary>
    private static readonly string[] s_specs =
    [
        "samples/Lines.Basic", "samples/Bars.Basic", "samples/StepLines.Area", "samples/Scatter.Bubbles",
        "samples/Pies.Basic", "samples/Pies.Icons", "samples/Pies.Gauge1", "samples/Polar.Basic",
        "samples/Financial.BasicCandlesticks", "samples/Heat.Basic", "samples/Sankeys.Basic", "samples/Treemaps.Basic",
        "samples/Design.LinearGradients", "samples/Design.RadialGradients", "samples/Design.StrokeDashArray",
        "samples/General.VisualElements", "samples/Lines.Zoom", "samples/Maps.World",
    ];

    /// <summary>The specs also painted with a tooltip (hovered at the center, as the oracle's hover suite).</summary>
    private static readonly HashSet<string> s_hover = ["samples/Lines.Basic", "samples/Bars.Basic", "samples/Pies.Basic"];

    private static async Task<int> Main(string[] args)
    {
        string? Arg(string name)
        {
            for (var i = 0; i + 1 < args.Length; i++)
                if (args[i] == name) return args[i + 1];
            return null;
        }
        var mode = Arg("--text") ?? "dwrite";
        var corpus = Arg("--corpus") ?? "corpus";
        var refs = Arg("--references");
        var world = Arg("--world");
        var output = Path.GetFullPath(Path.Combine(Arg("--out") ?? "artifacts/win2d", mode));
        var fonts = Arg("--fonts");
        var report = Arg("--report");
        var specs = new List<string>();
        for (var i = 0; i < args.Length; i++)
        {
            if (args[i].StartsWith("--", StringComparison.Ordinal)) { i++; continue; }
            specs.Add(args[i]);
        }
        if (specs.Count == 0) specs.AddRange(s_specs);
        if (mode == "table" && refs is null)
        {
            Console.Error.WriteLine("smoke: --text table needs --references");
            return 2;
        }

        ITextHost host = mode switch
        {
            "dwrite" => new DWriteTextHost(),
            "table" => TextTable.Load(Path.Combine(refs!, "text.json")),
            _ => throw new ArgumentException($"--text {mode}"),
        };
        if (fonts is not null)
            foreach (var file in Directory.GetFiles(fonts, "*.ttf").Order(StringComparer.Ordinal)) Win2DFonts.AddFontFile(file);
        Lvc.Initialize(new LvcOptions { TextHost = host });
        if (world is not null) Lvc.RegisterResource("world", File.ReadAllBytes(world));
        Console.WriteLine($"{Lvc.EngineVersion}; text: {mode}; output: {output}");

        using var device = new CanvasDevice(forceSoftwareRenderer: true);
        using var painter = new Win2DBufferPainter();
        var rows = new List<Row>();
        var failures = 0;
        foreach (var name in specs)
        {
            var spec = File.ReadAllText(Path.Combine(corpus, name + ".json"));
            var folder = Path.GetFullPath(Path.Combine(corpus, name[..name.IndexOf('/')]));
            Dictionary<string, float[]>? reference = null;
            if (mode == "table") reference = Frames.Read(Path.Combine(refs!, name + ".frames"));
            foreach (var suite in s_hover.Contains(name) ? new[] { "settled", "hover" } : ["settled"])
            {
                var first = Record(spec, folder, suite);
                var second = Record(spec, folder, suite);
                for (var c = 0; c < first.Count; c++)
                {
                    var key = $"{suite}.c{c}";
                    var row = new Row(name, key) { Floats = first[c].Length };
                    row.SameBuffer = c < second.Count && first[c].AsSpan().SequenceEqual(second[c]);
                    if (reference is not null)
                        row.EqualsReference = reference.TryGetValue(key, out var r) && r.AsSpan().SequenceEqual(first[c]);
                    foreach (var scale in new[] { 1f, 2f })
                    {
                        var file = Path.Combine(output, $"{name}.{key}{(scale == 1 ? "" : "@2x")}.png");
                        Directory.CreateDirectory(Path.GetDirectoryName(file)!);
                        var (pixels, w, h) = await Paint(device, painter, first[c], scale, file);
                        var (again, _, _) = await Paint(device, painter, first[c], scale, null);
                        var stable = pixels.AsSpan().SequenceEqual(again);
                        var painted = Painted(pixels);
                        if (scale == 1)
                        {
                            row.Stable = stable;
                            row.Painted = painted;
                            if (refs is not null && mode == "table")
                                row.Diff = await Compare(device, Path.Combine(refs, "png", $"{name}.{key}.png"), pixels, w, h);
                        }
                        else
                        {
                            row.Stable2x = stable;
                            row.Painted2x = painted;
                        }
                    }
                    var ok = row.Painted > 0.002 && row.Painted2x > 0.002 && row.Stable && row.Stable2x && row.SameBuffer
                        && row.EqualsReference != false;
                    if (!ok)
                    {
                        failures++;
                        Console.Error.WriteLine($"FAIL {name} {key}: painted {row.Painted:P1} / {row.Painted2x:P1} (2x), stable {row.Stable}/{row.Stable2x}, same buffer {row.SameBuffer}, equals reference {row.EqualsReference}");
                    }
                    rows.Add(row);
                    Console.WriteLine(row.Line());
                }
            }
        }
        var md = Report(mode, rows, failures);
        Console.WriteLine();
        Console.WriteLine(md);
        if (report is not null) File.AppendAllText(report, md);
        return failures == 0 ? 0 : 1;
    }

    /// <summary>Loads the spec at 900 x 600 on a frozen clock, measures, hovers the center for "hover", records every chart's frame.</summary>
    private static List<float[]> Record(string spec, string folder, string suite)
    {
        Lvc.SetClock(0);
        using var doc = LvcDocument.Load(spec, new LvcLoadOptions { NoAnimations = true, BaseDirectory = folder, Width = Width, Height = Height });
        foreach (var c in doc.Charts) c.Resize(Width, Height);
        foreach (var c in doc.Charts) c.Measure();
        if (suite == "hover")
            foreach (var c in doc.Charts) c.DebugHover(Width / 2, Height / 2);
        var frames = doc.Charts.Select(c => c.Frame() ? c.CopyBuffer() : []).ToList();
        Lvc.PollEvents();
        Lvc.UseRealClock();
        return frames;
    }

    /// <summary>Paints a frame on a transparent render target; returns its premultiplied BGRA pixels, saved as PNG when a file is given.</summary>
    private static async Task<(byte[] Pixels, int W, int H)> Paint(CanvasDevice device, Win2DBufferPainter painter, float[] frame, float scale, string? file)
    {
        int w = (int)MathF.Round(Width * scale), h = (int)MathF.Round(Height * scale);
        using var target = new CanvasRenderTarget(device, w, h, 96);
        using (var ds = target.CreateDrawingSession())
        {
            ds.Clear(Color.FromArgb(0, 0, 0, 0));
            painter.Paint(ds, frame, scale);
        }
        if (file is not null) await target.SaveAsync(file, CanvasBitmapFileFormat.Png);
        return (target.GetPixelBytes(), w, h);
    }

    /// <summary>The share of pixels that differ from the most frequent one (the background).</summary>
    private static double Painted(byte[] bgra)
    {
        var counts = new Dictionary<int, int>();
        for (var i = 0; i < bgra.Length; i += 4 * 7)
        {
            var v = BitConverter.ToInt32(bgra, i);
            counts[v] = counts.GetValueOrDefault(v) + 1;
        }
        var background = counts.MaxBy(p => p.Value).Key;
        var n = 0;
        for (var i = 0; i < bgra.Length; i += 4)
            if (BitConverter.ToInt32(bgra, i) != background) n++;
        return n / (bgra.Length / 4.0);
    }

    /// <summary>Per-pixel differences with the oracle's PNG (both premultiplied BGRA): any channel, more than 16, the largest.</summary>
    private static async Task<Diff?> Compare(CanvasDevice device, string oraclePng, byte[] ours, int w, int h)
    {
        if (!File.Exists(oraclePng)) return null;
        using var bitmap = await CanvasBitmap.LoadAsync(device, oraclePng, 96);
        if (bitmap.SizeInPixels.Width != w || bitmap.SizeInPixels.Height != h) return new Diff(-1, -1, -1);
        var theirs = bitmap.GetPixelBytes();
        int any = 0, visible = 0, max = 0;
        for (var i = 0; i < ours.Length; i += 4)
        {
            var d = 0;
            for (var k = 0; k < 4; k++) d = Math.Max(d, Math.Abs(ours[i + k] - theirs[i + k]));
            if (d > 0) any++;
            if (d > 16) visible++;
            max = Math.Max(max, d);
        }
        var n = w * (double)h;
        return new Diff(any / n, visible / n, max);
    }

    private sealed record Diff(double Any, double Visible, int Max);

    private sealed class Row(string spec, string key)
    {
        public string Spec { get; } = spec;
        public string Key { get; } = key;
        public int Floats;
        public double Painted, Painted2x;
        public bool Stable, Stable2x, SameBuffer;
        public bool? EqualsReference;
        public Diff? Diff;

        public string Line() => string.Create(CultureInfo.InvariantCulture,
            $"{Spec,-40} {Key,-12} {Floats,7} floats  painted {Painted,7:P1} (2x {Painted2x,7:P1})  stable {(Stable && Stable2x ? "yes" : "NO")}  same buffer {(SameBuffer ? "yes" : "NO")}{(EqualsReference is { } e ? $"  = reference {(e ? "yes" : "NO")}" : "")}{(Diff is { } d ? $"  vs oracle: {d.Any:P2} differ, {d.Visible:P2} by > 16, max {d.Max}" : "")}");
    }

    private static string Report(string mode, List<Row> rows, int failures)
    {
        var sb = new StringBuilder();
        var inv = CultureInfo.InvariantCulture;
        sb.AppendLine(inv, $"#### Text: {(mode == "table" ? "the oracle's table (Open Sans), compared with the oracle's PNGs" : "DirectWrite (DWriteTextHost)")}");
        sb.AppendLine();
        sb.AppendLine(inv, $"{rows.Count} frames, each painted at scale 1 and 2, twice: {rows.Count - failures} pass, {failures} fail (empty, unstable{(mode == "table" ? ", or not the reference's buffer" : "")}).");
        sb.AppendLine();
        var diffs = rows.Where(r => r.Diff is { Any: >= 0 }).Select(r => r.Diff!).ToList();
        if (mode == "table")
        {
            sb.AppendLine("| frame | drawn (not background) | = reference | differing pixels | by more than 16 | largest difference |");
            sb.AppendLine("|---|---:|---|---:|---:|---:|");
            foreach (var r in rows)
            {
                var d = r.Diff;
                sb.AppendLine(inv, $"| {r.Spec}.{r.Key} | {r.Painted:P1} | {(r.EqualsReference == true ? "yes" : "NO")} | {(d is { Any: >= 0 } ? d.Any.ToString("P2", inv) : "-")} | {(d is { Any: >= 0 } ? d.Visible.ToString("P2", inv) : "-")} | {(d is { Any: >= 0 } ? d.Max.ToString(inv) : "-")} |");
            }
            if (diffs.Count > 0)
            {
                var any = diffs.Select(d => d.Any).Order().ToList();
                var visible = diffs.Select(d => d.Visible).Order().ToList();
                sb.AppendLine();
                sb.AppendLine(inv, $"Against the oracle's SkiaSharp PNGs ({diffs.Count} frames): median {any[any.Count / 2]:P2} of the pixels differ (max {any[^1]:P2}); median {visible[visible.Count / 2]:P2} by more than 16 of 255 (max {visible[^1]:P2}).");
            }
        }
        else
        {
            sb.AppendLine("| frame | floats | drawn, scale 1 | drawn, scale 2 | stable |");
            sb.AppendLine("|---|---:|---:|---:|---|");
            foreach (var r in rows)
                sb.AppendLine(inv, $"| {r.Spec}.{r.Key} | {r.Floats} | {r.Painted:P1} | {r.Painted2x:P1} | {(r.Stable && r.Stable2x && r.SameBuffer ? "yes" : "NO")} |");
        }
        if (!Win2DBufferPainter.Approximations.IsEmpty)
        {
            sb.AppendLine();
            sb.AppendLine("Approximated by the painter: " + string.Join("; ",
                Win2DBufferPainter.Approximations.OrderBy(p => p.Key, StringComparer.Ordinal).Select(p => $"{p.Key} ({p.Value})")) + ".");
        }
        sb.AppendLine();
        return sb.ToString();
    }
}
