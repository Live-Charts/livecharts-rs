// The conformance corpus through the .NET bindings (LiveChartsRs.Native over lvc.dll / liblvc): every spec and suite
// of the oracle's references, driven exactly as crates/livecharts-native/tests/c/conformance.c drives them through
// lvc.h, with every engine call made through the bindings, and every frame compared with the reference bit for bit.
// Text is measured by the host: an ITextHost answering from the oracle's recorded table (references/text.json); a
// question the table does not have fails the suite. Before the corpus, a few checks of the bindings themselves
// (statuses as exceptions, handles, events, host functions).
//
//   LiveChartsRs.Native.Conformance --references <dir> --corpus <dir> --world <world.geojson> [spec ...]
//
// Exit status: 0 when every check and every suite the oracle produced passes, 1 otherwise, 2 on a usage error.
using System.Diagnostics;
using System.Text;
using System.Text.Json;
using LiveChartsRs.Native;

namespace LiveChartsRs.Native.Conformance;

internal static class Program
{
    private const float Width = 900, Height = 600;
    private const int ZoomFitDelay = 300;
    private static readonly string[] s_suites = ["settled", "hover", "anim", "steps"];

    private static int Main(string[] args)
    {
        string Arg(string name, string? fallback)
        {
            for (var i = 0; i + 1 < args.Length; i++)
                if (args[i] == name) return args[i + 1];
            return fallback!;
        }
        var refs = Arg("--references", "artifacts/references");
        var corpus = Arg("--corpus", "corpus");
        var world = Arg("--world", null);
        var names = new List<string>();
        for (var i = 0; i < args.Length; i++)
        {
            if (args[i].StartsWith("--", StringComparison.Ordinal)) { i++; continue; }
            names.Add(args[i]);
        }
        if (names.Count == 0)
        {
            var manifest = Path.Combine(refs, "manifest.tsv");
            if (!File.Exists(manifest)) { Console.Error.WriteLine($"conformance: cannot read {manifest}"); return 2; }
            foreach (var line in File.ReadLines(manifest))
            {
                var tab = line.IndexOf('\t');
                if (line.StartsWith('#') || tab < 0 || line.StartsWith("text.json", StringComparison.Ordinal)) continue;
                var name = line[..tab];
                if (names.Count > 0 && names[^1] == name) continue;
                names.Add(name);
            }
            names.Sort(StringComparer.Ordinal);
        }

        var stopwatch = Stopwatch.StartNew();
        TextTable texts;
        try
        {
            texts = TextTable.Load(Path.Combine(refs, "text.json"));
        }
        catch (Exception e)
        {
            Console.Error.WriteLine($"conformance: {e.Message}");
            return 2;
        }
        var logs = new List<string>();
        Lvc.Initialize(new LvcOptions { TextHost = texts, OnLog = (level, m) => { lock (logs) logs.Add($"{level}: {m}"); } });
        Console.WriteLine($"{Lvc.EngineVersion} (API {Lvc.ApiVersion >> 16}.{Lvc.ApiVersion & 0xffff}), .NET {Environment.Version}");
        if (world is not null) Lvc.RegisterResource("world", File.ReadAllBytes(world));

        var bindingFailures = BindingChecks.Run(texts);

        Console.WriteLine($"{"spec",-48} {"settled",-22} {"hover",-22} {"anim",-22} {"steps",-22}");
        int pass = 0, fail = 0, oracle = 0, framesEqual = 0, framesTotal = 0, events = 0;
        foreach (var name in names)
        {
            var slash = name.IndexOf('/');
            var folder = Path.Combine(corpus, slash > 0 ? name[..slash] : "");
            using var doc = JsonDocument.Parse(File.ReadAllBytes(Path.Combine(refs, name + ".json")));
            var spec = File.ReadAllBytes(Path.Combine(corpus, name + ".json"));
            var reference = Frames.Read(Path.Combine(refs, name + ".frames"));
            var cells = new string[4];
            for (var k = 0; k < 4; k++)
            {
                cells[k] = "-";
                if (!doc.RootElement.TryGetProperty("suites", out var suites) || !suites.TryGetProperty(s_suites[k], out var suite)) continue;
                if (suite.TryGetProperty("error", out var error) && error.ValueKind != JsonValueKind.Null)
                {
                    cells[k] = "oracle error";
                    oracle++;
                    continue;
                }
                var run = new Run(doc.RootElement, spec, folder);
                texts.ResetMisses();
                bool ok;
                try
                {
                    ok = k switch { 0 or 1 => run.Settled(s_suites[k]), 2 => run.Animated(), _ => run.Stepped() };
                }
                catch (LvcException e)
                {
                    ok = run.Fail(e.Message);
                }
                run.Drain();
                run.Document?.Dispose();
                Lvc.UseRealClock();
                if (ok && texts.Misses > 0) ok = run.Fail($"text question not in the oracle's table: {texts.FirstMiss}");
                int passed = 0, total;
                if (ok) ok = run.Compare(s_suites[k], reference, out passed, out total);
                else total = run.Got.Count;
                framesEqual += passed;
                framesTotal += total;
                events += run.Events;
                if (ok)
                {
                    pass++;
                    cells[k] = $"pass {passed}/{total}";
                }
                else
                {
                    fail++;
                    cells[k] = $"FAIL {passed}/{total}";
                    Console.Error.WriteLine($"FAIL {name} {s_suites[k]}: {run.Error}");
                }
            }
            Console.WriteLine($"{name,-48} {cells[0],-22} {cells[1],-22} {cells[2],-22} {cells[3],-22}");
        }
        Console.WriteLine();
        Console.WriteLine($"{names.Count} specs, {pass + fail} suites through the .NET bindings: {pass} pass (bit-exact), {fail} fail, {oracle} skipped by the oracle");
        Console.WriteLine($"frames equal: {framesEqual} of {framesTotal}; events polled: {events}; binding checks failed: {bindingFailures}; {stopwatch.Elapsed.TotalSeconds:F1} s");
        if (Lvc.TextHostException is { } thrown) Console.Error.WriteLine($"a text-host callback threw: {thrown}");
        return fail > 0 || bindingFailures > 0 ? 1 : 0;
    }

    /// <summary>One suite of one spec, driven as drive.rs / conformance.c drive it.</summary>
    private sealed class Run(JsonElement doc, byte[] spec, string baseDir)
    {
        public LvcDocument? Document;
        public readonly List<(string Key, float[] Data)> Got = [];
        public string? Error;
        public int Events;

        public bool Fail(string message)
        {
            Error ??= message;
            return false;
        }

        public void Drain() => Events += Lvc.PollEvents();

        private void Record(LvcChart chart, string key) => Got.Add((key, chart.Frame() ? chart.CopyBuffer() : []));

        /// <summary>Loads the spec at 900 x 600 and measures every chart (drive.rs: open).</summary>
        private IReadOnlyList<LvcChart> Open(bool animations)
        {
            Document = LvcDocument.Load(spec, new LvcLoadOptions
            {
                NoAnimations = !animations, BaseDirectory = baseDir, Width = Width, Height = Height, Scale = 1,
            });
            var charts = Document.Charts;
            foreach (var c in charts) c.Resize(Width, Height, 1);
            foreach (var c in charts) c.Measure();
            return charts;
        }

        private static bool Point(JsonElement e, string property, out float x, out float y)
        {
            x = y = 0;
            if (!e.TryGetProperty(property, out var v) || v.ValueKind != JsonValueKind.Array || v.GetArrayLength() < 2) return false;
            x = (float)v[0].GetDouble();
            y = (float)v[1].GetDouble();
            return true;
        }

        private static long Number(JsonElement e, string property, long fallback) =>
            e.ValueKind == JsonValueKind.Object && e.TryGetProperty(property, out var v) && v.ValueKind == JsonValueKind.Number
                ? (long)v.GetDouble()
                : fallback;

        private JsonElement SuiteLog(string suite) =>
            doc.TryGetProperty("suites", out var s) && s.TryGetProperty(suite, out var x) && x.TryGetProperty("log", out var log) ? log : default;

        /// <summary>An operation the oracle also rejected ("t=&lt;at&gt; op failed" in its log) is skipped on both sides.</summary>
        private static bool OracleRejected(JsonElement log, long at)
        {
            if (log.ValueKind != JsonValueKind.Array) return false;
            var prefix = $"t={at} op failed";
            foreach (var l in log.EnumerateArray())
                if (l.ValueKind == JsonValueKind.String && l.GetString()!.StartsWith(prefix, StringComparison.Ordinal)) return true;
            return false;
        }

        private void ApplyOps(JsonElement e, JsonElement log, long at)
        {
            if (!e.TryGetProperty("ops", out var ops) || ops.ValueKind != JsonValueKind.Array) return;
            foreach (var op in ops.EnumerateArray())
            {
                try
                {
                    Document!.Apply(op.GetRawText());
                }
                catch (LvcException) when (OracleRejected(log, at))
                {
                }
            }
        }

        public bool Settled(string suite)
        {
            Lvc.SetClock(0);
            var charts = Open(false);
            float x, y;
            bool hasPointer;
            if (suite == "hover")
            {
                (x, y) = (Width / 2, Height / 2);
                hasPointer = true;
            }
            else
            {
                hasPointer = Point(doc, "settledPointer", out x, out y);
            }
            if (hasPointer)
                foreach (var c in charts) c.DebugHover(x, y);
            for (var i = 0; i < charts.Count; i++) Record(charts[i], $"{suite}.c{i}");
            return true;
        }

        public bool Animated()
        {
            var s = doc.GetProperty("schedule");
            var events = s.TryGetProperty("events", out var ev) && ev.ValueKind == JsonValueKind.Array ? ev : default;
            var log = SuiteLog("anim");
            long from = Number(s, "from", 0), to = Number(s, "to", 0), step = Number(s, "step", 50);
            var next = 0;
            var count = events.ValueKind == JsonValueKind.Array ? events.GetArrayLength() : 0;
            Lvc.SetClock(0);
            var charts = Open(true);
            for (var t = from; t <= to; t += step)
            {
                while (next < count && Number(events[next], "at", 0) <= t)
                {
                    var e = events[next++];
                    var at = Number(e, "at", 0);
                    var click = Point(e, "click", out var cx, out var cy);
                    Lvc.SetClock(at);
                    ApplyOps(e, log, at);
                    if (click)
                    {
                        // the hover at the point, then the spec's pointer events without the chart's handlers
                        charts[0].DebugHover(cx, cy);
                        charts[0].DebugPointerEvent(LvcPointerKind.Move, cx, cy, false);
                        charts[0].DebugPointerEvent(LvcPointerKind.Down, cx, cy, true);
                        charts[0].DebugPointerEvent(LvcPointerKind.Up, cx, cy, false);
                    }
                    foreach (var c in charts) c.Measure();
                    if (Point(e, "move", out var mx, out var my))
                        foreach (var c in charts) c.DebugHover(mx, my);
                    if (click) charts[0].DebugHover(cx, cy);
                }
                Lvc.SetClock(t);
                for (var i = 0; i < charts.Count; i++)
                {
                    Record(charts[i], $"anim.c{i}.t{t}");
                    // a forced update (a globe rotating) is measured at once, at the frame's time
                    if ((charts[i].Pending & LvcPending.Forced) != 0) charts[i].Measure();
                }
            }
            return true;
        }

        private static void Gesture(LvcChart chart, JsonElement g)
        {
            var kind = g[0].GetString() switch
            {
                "move" or "drag" => LvcPointerKind.Move,
                "down" => LvcPointerKind.Down,
                "up" => LvcPointerKind.Up,
                "leave" => LvcPointerKind.Leave,
                "wheel" => LvcPointerKind.Wheel,
                "pinch" => LvcPointerKind.Pinch,
                var other => throw new InvalidDataException($"gesture {other}"),
            };
            float At(int i) => g.GetArrayLength() > i && g[i].ValueKind == JsonValueKind.Number ? (float)g[i].GetDouble() : 0;
            var value = At(3);
            var button = kind is LvcPointerKind.Down or LvcPointerKind.Up ? (LvcButton)(int)value : LvcButton.Primary;
            chart.Pointer(kind, At(1), At(2), button, value);
        }

        public bool Stepped()
        {
            var s = doc.GetProperty("steps");
            var events = s.TryGetProperty("events", out var ev) && ev.ValueKind == JsonValueKind.Array ? ev : default;
            var log = SuiteLog("steps");
            long from = Number(s, "from", 0), to = Number(s, "to", 0), step = Number(s, "step", 50);
            var next = 0;
            var count = events.ValueKind == JsonValueKind.Array ? events.GetArrayLength() : 0;
            Lvc.SetClock(0);
            var charts = Open(true);
            var fits = new long[charts.Count]; // when each chart's zoom fit is due
            Array.Fill(fits, -1);
            for (var t = from; t <= to; t += step)
            {
                for (var i = 0; i < charts.Count; i++)
                {
                    if (fits[i] < 0 || fits[i] > t) continue;
                    Lvc.SetClock(fits[i]);
                    fits[i] = -1;
                    charts[i].ZoomFit();
                    // the updates the fit requested, in chart order
                    foreach (var c in charts)
                        if ((c.Pending & LvcPending.Update) != 0) c.Measure();
                    Drain();
                }
                while (next < count && Number(events[next], "at", 0) <= t)
                {
                    var e = events[next++];
                    var at = Number(e, "at", 0);
                    var target = (int)Number(e, "chart", 0);
                    Lvc.SetClock(at);
                    if (target >= charts.Count) return Fail("a step's chart is out of range");
                    var h = charts[target];
                    if (e.TryGetProperty("pointer", out var pointer) && pointer.ValueKind == JsonValueKind.Array)
                        foreach (var g in pointer.EnumerateArray()) Gesture(h, g);
                    if ((h.Pending & LvcPending.ZoomFit) != 0) fits[target] = at + ZoomFitDelay;
                    ApplyOps(e, log, at);
                    if (e.TryGetProperty("reattach", out var reattach) && reattach.ValueKind == JsonValueKind.True)
                    {
                        foreach (var c in charts)
                        {
                            c.Attach(false);
                            c.Attach(true);
                        }
                    }
                    foreach (var c in charts) c.Measure();
                    Drain();
                }
                Lvc.SetClock(t);
                for (var i = 0; i < charts.Count; i++) Record(charts[i], $"steps.c{i}.t{t}");
            }
            return true;
        }

        /// <summary>Compares the recorded frames with the reference's, float for float (bit patterns).</summary>
        public bool Compare(string suite, Dictionary<string, float[]> reference, out int passed, out int total)
        {
            passed = 0;
            var list = doc.GetProperty("suites").GetProperty(suite).TryGetProperty("frames", out var l) ? l : default;
            total = list.ValueKind == JsonValueKind.Array ? list.GetArrayLength() : 0;
            if (total != Got.Count) return Fail($"{Got.Count} frames, the reference has {total}");
            for (var i = 0; i < total; i++)
            {
                var key = list[i].GetProperty("key").GetString();
                var (mine, data) = Got[i];
                if (key is null || key != mine || !reference.TryGetValue(key, out var theirs))
                {
                    Fail($"frame {mine}: missing or out of order");
                    continue;
                }
                var same = true;
                for (var k = 0; same && k < theirs.Length && k < data.Length; k++)
                {
                    if (BitConverter.SingleToInt32Bits(theirs[k]) != BitConverter.SingleToInt32Bits(data[k]))
                    {
                        same = false;
                        Fail($"{key}: float {k} of {theirs.Length}: {theirs[k]} expected, {data[k]} found");
                    }
                }
                if (same && theirs.Length != data.Length)
                {
                    same = false;
                    Fail($"{key}: {theirs.Length} floats expected, {data.Length} found");
                }
                if (same) passed++;
            }
            return passed == total;
        }
    }
}

/// <summary>The references' .frames files.</summary>
internal static class Frames
{
    /// <summary>Per frame: a 7-bit-encoded length + UTF-8 key, an int32 count, count float32 (little endian).</summary>
    public static Dictionary<string, float[]> Read(string path)
    {
        var frames = new Dictionary<string, float[]>(StringComparer.Ordinal);
        using var r = new BinaryReader(File.OpenRead(path), Encoding.UTF8);
        while (r.BaseStream.Position < r.BaseStream.Length)
        {
            var key = r.ReadString();
            var data = new float[r.ReadInt32()];
            for (var k = 0; k < data.Length; k++) data[k] = r.ReadSingle();
            frames[key] = data;
        }
        return frames;
    }
}
