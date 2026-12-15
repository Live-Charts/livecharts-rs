using System.Diagnostics;
using System.Text.Json;
using System.Text.Json.Nodes;
using LvcEngine;

namespace Oracle;

/// <summary>
/// The .NET side of the benchmark: the same measurements the Rust runner makes (crates/conformance, `bench`), on the
/// same specs, with text answered from the same table (text.json), so both engines do the same work.
/// Per spec and run: firstChartMs (load + resize + measure + first frame, animations off, warm), frameMs (one measure
/// plus one frame, the "layout + record" cost), introFrameMs (one frame of the intro animation on the controlled
/// clock, no measure), and from the last run the bytes allocated by the first chart and per frame, and the live heap
/// the chart keeps (retainedBytes). Once per process: coldFirstChartMs (the first chart of the process, JIT
/// included) and the process's peak resident memory.
/// </summary>
public static class Bench
{
    public const int Iterations = 20;

    public static JsonObject Run(string corpus, List<string> names, int runs)
    {
        var specs = new JsonObject();
        double cold = -1;
        foreach (var name in names)
        {
            var path = Path.Combine(corpus, name + ".json");
            var (json, _) = Conformance.Load(path);
            var dir = Path.GetDirectoryName(Path.GetFullPath(path))!;
            if (cold < 0) cold = FirstChart(json, dir, out _, out _, out _);
            FirstChart(json, dir, out _, out _, out _); // warm-up
            var first = new JsonArray();
            var frame = new JsonArray();
            var intro = new JsonArray();
            long firstAlloc = 0, frameAlloc = 0, retained = 0;
            for (var r = 0; r < runs; r++)
            {
                first.Add(JsonValue.Create(FirstChart(json, dir, out firstAlloc, out retained, out var doc)));
                frame.Add(JsonValue.Create(Frames(doc, out frameAlloc)));
                doc.Unload();
                intro.Add(JsonValue.Create(Intro(json, dir)));
            }
            specs[name] = new JsonObject
            {
                ["firstChartMs"] = first,
                ["frameMs"] = frame,
                ["introFrameMs"] = intro,
                ["firstChartAllocBytes"] = firstAlloc,
                ["frameAllocBytes"] = frameAlloc,
                ["retainedBytes"] = retained,
            };
        }
        using var process = Process.GetCurrentProcess();
        return new JsonObject
        {
            ["engine"] = "dotnet",
            ["runtime"] = System.Runtime.InteropServices.RuntimeInformation.FrameworkDescription +
                (System.Runtime.CompilerServices.RuntimeFeature.IsDynamicCodeCompiled ? " (JIT)" : " (NativeAOT)"),
            ["runs"] = runs,
            ["iterations"] = Iterations,
            ["coldFirstChartMs"] = cold,
            ["peakRssBytes"] = process.PeakWorkingSet64,
            ["specs"] = specs,
        };
    }

    private static double FirstChart(string json, string dir, out long allocated, out long retained, out SpecDocument doc)
    {
        var before = GC.GetTotalMemory(true);
        var alloc0 = GC.GetAllocatedBytesForCurrentThread();
        var sw = Stopwatch.StartNew();
        HostEngine.SetClock(0);
        doc = Conformance.OpenForBench(json, animations: false, dir);
        foreach (var c in doc.Charts) c.View.Resize(Conformance.Width, Conformance.Height);
        foreach (var c in doc.Charts) c.View.MeasureNow();
        foreach (var c in doc.Charts) Conformance.Record(c);
        var ms = sw.Elapsed.TotalMilliseconds;
        allocated = GC.GetAllocatedBytesForCurrentThread() - alloc0;
        retained = GC.GetTotalMemory(true) - before;
        return ms;
    }

    private static double Frames(SpecDocument doc, out long allocatedPerFrame)
    {
        var alloc0 = GC.GetAllocatedBytesForCurrentThread();
        var sw = Stopwatch.StartNew();
        for (var i = 0; i < Iterations; i++)
            foreach (var c in doc.Charts)
            {
                c.View.MeasureNow();
                Conformance.Record(c);
            }
        var ms = sw.Elapsed.TotalMilliseconds / Iterations;
        allocatedPerFrame = (GC.GetAllocatedBytesForCurrentThread() - alloc0) / Iterations;
        HostEngine.SetClock(-1);
        return ms;
    }

    private static double Intro(string json, string dir)
    {
        HostEngine.SetClock(0);
        var doc = Conformance.OpenForBench(json, animations: true, dir);
        foreach (var c in doc.Charts) c.View.Resize(Conformance.Width, Conformance.Height);
        foreach (var c in doc.Charts) c.View.MeasureNow();
        foreach (var c in doc.Charts) Conformance.Record(c);
        var sw = Stopwatch.StartNew();
        for (var i = 1; i <= Iterations; i++)
        {
            HostEngine.SetClock(16 * i);
            foreach (var c in doc.Charts) Conformance.Record(c);
        }
        var ms = sw.Elapsed.TotalMilliseconds / Iterations;
        doc.Unload();
        HostEngine.SetClock(-1);
        return ms;
    }

    public static void Write(JsonObject result, string path) =>
        File.WriteAllText(path, result.ToJsonString(new JsonSerializerOptions { WriteIndented = true }) + "\n");
}
