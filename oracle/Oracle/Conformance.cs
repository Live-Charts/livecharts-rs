using System.Text.Json;
using System.Text.Json.Nodes;
using LiveChartsCore.Drawing;
using LiveChartsCore.Kernel.Sketches;
using LiveChartsGeneratedCode;
using LiveChartsSpec;
using LvcEngine;
using SkiaSharp.Recording;

namespace Oracle;

/// <summary>A recorded frame: its key ("settled.c0", "hover.c0", "anim.c0.t50") and its buffer v2 floats; an empty
/// buffer means "unchanged since the previous frame of this chart" (the engine had nothing to draw).</summary>
public sealed record Frame(string Key, float[] Floats);

/// <summary>One suite of a spec: its frames, or the error that stopped it, and what it logged.</summary>
public sealed record SuiteResult(string Suite, List<Frame> Frames, string? Error, List<string> Log);

/// <summary>
/// The conformance driver: the exact sequence of engine calls that produces every reference frame. The Rust runner
/// (crates/conformance) makes the same calls in the same order; oracle/README.md describes them. Every step is
/// synchronous on the controlled clock: LiveCharts' update throttle is pushed out of the way (an update requested by
/// the spec never runs by itself) and the driver measures where a live control's throttled update would run.
/// </summary>
public static class Conformance
{
    public const int Width = 900, Height = 600;

    /// <summary>Intro frames for specs without their own "animation" block.</summary>
    public const long IntroTo = 1200, IntroStep = 50;

    private static readonly JsonDocumentOptions s_options = new() { CommentHandling = JsonCommentHandling.Skip, AllowTrailingCommas = true };
    private static readonly CommandBuffer s_recorder = new();

    /// <summary>Reads a spec file: its JSON (without the test-only block) and the root element (with it).</summary>
    public static (string Json, JsonElement Root) Load(string path)
    {
        var text = File.ReadAllText(path);
        using var doc = JsonDocument.Parse(text, s_options);
        var root = doc.RootElement.Clone();
        var node = JsonNode.Parse(text, documentOptions: s_options)!.AsObject();
        node.Remove("test");
        if (node["charts"] is JsonArray charts)
            foreach (var c in charts) (c as JsonObject)?.Remove("test");
        return (node.ToJsonString(), root);
    }

    /// <summary>The animation schedule: the spec's "test.animation" block (placeholders resolved), or the intro.</summary>
    public static JsonObject Schedule(JsonElement root)
    {
        var anim = root.TryGetProperty("test", out var t) && t.TryGetProperty("animation", out var a) ? a : default;
        long from = 0, to = IntroTo, step = IntroStep;
        if (anim.ValueKind == JsonValueKind.Object && anim.TryGetProperty("frames", out var fr))
        {
            from = fr.GetProperty("from").GetInt64(); to = fr.GetProperty("to").GetInt64(); step = fr.GetProperty("step").GetInt64();
        }
        var refs = new RefResolver(root);
        var events = new JsonArray();
        if (anim.ValueKind == JsonValueKind.Object && anim.TryGetProperty("events", out var ev))
            foreach (var e in ev.EnumerateArray().OrderBy(e => e.GetProperty("at").GetInt64()))
            {
                var o = new JsonObject { ["at"] = e.GetProperty("at").GetInt64() };
                var ops = new JsonArray();
                if (e.TryGetProperty("spec", out var s))
                    foreach (var op in s.ValueKind == JsonValueKind.Array ? s.EnumerateArray().ToList() : [s])
                        ops.Add(JsonNode.Parse(refs.Resolve(op).GetRawText()));
                o["ops"] = ops;
                foreach (var name in new[] { "move", "click" })
                    if (e.TryGetProperty(name, out var p)) o[name] = new JsonArray(p[0].GetSingle(), p[1].GetSingle());
                events.Add(o);
            }
        return new JsonObject { ["from"] = from, ["to"] = to, ["step"] = step, ["events"] = events };
    }

    /// <summary>When the steps suite runs its first step, and how long a step lasts without its own "wait".</summary>
    public const long StepsStart = 1000, StepLength = 500, StepsTail = 1000;

    /// <summary>
    /// The steps suite's schedule: the spec's "test.steps" (the dynamic tests, SPEC.md 5b) as a host drives them, or
    /// null when the spec has none. Step k runs at <c>at</c> = 1000 ms, then each step <c>wait</c> ms (500 by
    /// default) after the previous one; frames every 50 ms from 0 to 1000 ms after the last step. A step's pointer
    /// input becomes gestures on its chart ("chart": an id or an index; the first chart by default), in this order: a
    /// click (move, down, up), a move, a drag (move, down, a pressed move to each later point, up at the last; "button":
    /// "secondary" presses the secondary button for the click and the drag), wheel steps ([x, y, deltaY]), pinch steps
    /// ([x, y, scale]) and a leave ("leave": true). Then its operations run (placeholders resolved as the anim suite's),
    /// then "reattach" takes every chart out of the view and puts it back (Unload, Load). The sample side of a step
    /// ("ref") is the real sample's and is not run.
    /// </summary>
    public static JsonObject? StepsSchedule(JsonElement root)
    {
        if (!root.TryGetProperty("test", out var t) || !t.TryGetProperty("steps", out var steps)) return null;
        var refs = new RefResolver(root);
        var ids = (root.TryGetProperty("charts", out var cs) ? cs.EnumerateArray().ToList() : [root])
            .Select((c, i) => c.TryGetProperty("id", out var id) ? id.GetString()! : $"chart{i}").ToList();
        var events = new JsonArray();
        var at = StepsStart;
        foreach (var step in steps.EnumerateArray())
        {
            var o = new JsonObject { ["at"] = at };
            if (step.TryGetProperty("chart", out var target))
            {
                var index = target.ValueKind == JsonValueKind.Number ? target.GetInt32() : ids.IndexOf(target.GetString()!);
                if (index < 0 || index >= ids.Count) throw new InvalidOperationException($"a step targets the unknown chart {target}");
                o["chart"] = index;
            }
            var secondary = step.TryGetProperty("button", out var b) && b.GetString() == "secondary";
            var gestures = new JsonArray();
            void Gesture(string kind, JsonElement p, float? value = null)
            {
                var g = new JsonArray(kind, p[0].GetSingle(), p[1].GetSingle());
                if (value is { } v) g.Add(v);
                gestures.Add(g);
            }
            JsonElement[] List(JsonElement v) => v[0].ValueKind == JsonValueKind.Array ? [.. v.EnumerateArray()] : [v];
            if (step.TryGetProperty("click", out var ck))
            {
                Gesture("move", ck); Gesture("down", ck, secondary ? 2 : null); Gesture("up", ck, secondary ? 2 : null);
            }
            if (step.TryGetProperty("move", out var mv)) Gesture("move", mv);
            if (step.TryGetProperty("drag", out var dg))
            {
                var points = dg.EnumerateArray().ToList();
                Gesture("move", points[0]); Gesture("down", points[0], secondary ? 2 : null);
                foreach (var p in points.Skip(1)) Gesture("drag", p);
                Gesture("up", points[^1], secondary ? 2 : null);
            }
            if (step.TryGetProperty("wheel", out var wh)) foreach (var w in List(wh)) Gesture("wheel", w, w[2].GetSingle());
            if (step.TryGetProperty("pinch", out var pn)) foreach (var p in List(pn)) Gesture("pinch", p, p[2].GetSingle());
            if (step.TryGetProperty("leave", out var lv) && lv.GetBoolean()) gestures.Add(new JsonArray("leave", 0f, 0f));
            o["pointer"] = gestures;
            var ops = new JsonArray();
            if (step.TryGetProperty("spec", out var s))
                foreach (var op in s.ValueKind == JsonValueKind.Array ? s.EnumerateArray().ToList() : [s])
                    ops.Add(JsonNode.Parse(refs.Resolve(op).GetRawText()));
            o["ops"] = ops;
            if (step.TryGetProperty("reattach", out var ra) && ra.GetBoolean()) o["reattach"] = true;
            events.Add(o);
            at += step.TryGetProperty("wait", out var w2) ? w2.GetInt64() : StepLength;
        }
        return new JsonObject { ["from"] = 0L, ["to"] = at - StepLength + StepsTail, ["step"] = IntroStep, ["events"] = events };
    }

    /// <summary>The zoom's debounce (CartesianChartEngine._zoommingDebouncer): FitAllOnZoom runs this long after the
    /// last wheel or pinch step.</summary>
    public const long ZoomFitDelay = 300;

    /// <summary>The pointer of the settled frame ("test.pointer"), if the spec has one.</summary>
    public static LvcPoint? SettledPointer(JsonElement root) =>
        root.TryGetProperty("test", out var t) && t.TryGetProperty("pointer", out var p)
            ? new LvcPoint(p[0].GetSingle(), p[1].GetSingle())
            : null;

    /// <summary>Opens a spec as the driver does (the benchmark measures the same steps).</summary>
    public static SpecDocument OpenForBench(string json, bool animations, string baseDirectory) => Open(json, animations, baseDirectory);

    private static SpecDocument Open(string json, bool animations, string baseDirectory)
    {
        // the update throttle: an update the spec requests (load, resize, data changes) would run 50 ms of real time
        // later on a pool thread, at whatever the controlled clock is then; pushed out to a day, it never runs and
        // the driver measures instead. The default covers updates requested while the spec is applied, before the
        // hook below runs; CheckMeasures catches any measure the driver did not ask for.
        LiveChartsCore.LiveCharts.DefaultSettings.UpdateThrottlingTimeout = TimeSpan.FromDays(1);
        SpecResources.BaseDirectory = baseDirectory;
        return SpecDocument.Load(0, json, animations, (_, _) => { }, view =>
        {
            if (view is IChartView chart) chart.UpdaterThrottler = TimeSpan.FromDays(1);
            Internals.PushOutPointerThrottlers(view.CoreEngine);
            Internals.PushOutZoomDebouncer(view.CoreEngine);
        },
        // a map forces its updates (center, rotateTo, a validated frame while the globe rotates): they skip the
        // throttle and measure at once on a pool thread; with them dropped, the driver measures where they would
        view => Internals.DropForcedUpdates(view.CoreEngine));
    }

    private static readonly Dictionary<ChartHost, int> s_measures = [];

    private static void Measure(SpecDocument doc)
    {
        foreach (var c in doc.Charts) MeasureNow(c);
    }

    private static void MeasureNow(ChartHost chart)
    {
        chart.View.MeasureNow();
        s_measures[chart] = s_measures.GetValueOrDefault(chart) + 1;
    }

    /// <summary>Every measure of the run was the driver's: a measure from anywhere else (a throttled update on a pool
    /// thread) would run at an arbitrary clock time and make the references depend on the machine's speed.</summary>
    private static void CheckMeasures(SpecDocument doc)
    {
        foreach (var c in doc.Charts)
        {
            // maps do not raise Measuring (SourceGenDrawnView.Measures stays 0)
            if (c.View.Measures != 0 && c.View.Measures != s_measures.GetValueOrDefault(c))
                throw new InvalidOperationException(
                    $"chart {c.Index} measured {c.View.Measures} times, the driver asked for {s_measures.GetValueOrDefault(c)}: an update ran outside the schedule");
            if (c.View.Running != 0) throw new InvalidOperationException($"chart {c.Index}: a measure is still running on another thread");
        }
        s_measures.Clear();
    }

    /// <summary>Records a frame of the chart (the benchmark's frame step).</summary>
    public static int Record(ChartHost chart) => chart.View.RenderFrame(s_recorder) ? s_recorder.Span.Length : 0;

    private static float[] RenderFrame(ChartHost chart) =>
        chart.View.RenderFrame(s_recorder) ? s_recorder.Span.ToArray() : [];

    private static void Hover(ChartHost chart, LvcPoint point) => Internals.MovePointer(chart.View.CoreEngine, point);

    /// <summary>settled (animations off) or hover (the same, pointer at the center of every chart).</summary>
    public static SuiteResult Settled(string suite, string json, JsonElement root, string baseDirectory)
    {
        var frames = new List<Frame>();
        var log = new List<string>();
        HostEngine.SetClock(0);
        SpecDocument? doc = null;
        try
        {
            doc = Open(json, animations: false, baseDirectory);
            foreach (var c in doc.Charts) c.View.Resize(Width, Height);
            Measure(doc);
            var pointer = suite == "hover" ? new LvcPoint(Width / 2f, Height / 2f) : SettledPointer(root);
            if (pointer is { } p) foreach (var c in doc.Charts) Hover(c, p);
            for (var i = 0; i < doc.Charts.Count; i++) frames.Add(new Frame($"{suite}.c{i}", RenderFrame(doc.Charts[i])));
            CheckMeasures(doc);
            return new SuiteResult(suite, frames, null, log);
        }
        catch (Exception ex)
        {
            return new SuiteResult(suite, frames, Message(ex), log);
        }
        finally
        {
            s_measures.Clear();
            doc?.Unload();
            HostEngine.SetClock(-1);
        }
    }

    /// <summary>anim: animations on, the controlled clock, the schedule's events, a frame every step.</summary>
    public static SuiteResult Animated(string json, JsonObject schedule, string baseDirectory)
    {
        var frames = new List<Frame>();
        var log = new List<string>();
        HostEngine.SetClock(0);
        SpecDocument? doc = null;
        try
        {
            doc = Open(json, animations: true, baseDirectory);
            foreach (var c in doc.Charts) c.View.Resize(Width, Height);
            Measure(doc);

            long from = (long)schedule["from"]!, to = (long)schedule["to"]!, step = (long)schedule["step"]!;
            var events = schedule["events"]!.AsArray();
            var next = 0;
            for (var time = from; time <= to; time += step)
            {
                while (next < events.Count && (long)events[next]!["at"]! <= time)
                {
                    var e = events[next++]!;
                    var at = (long)e["at"]!;
                    HostEngine.SetClock(at);
                    foreach (var op in e["ops"]!.AsArray())
                    {
                        try { doc.Apply(op!.ToJsonString()); }
                        catch (Exception ex) { log.Add($"t={at} op failed: {Message(ex)}"); }
                    }
                    var click = Point(e["click"]);
                    if (click is { } ck)
                    {
                        // input as a host forwards it: the hover pipeline at the point, then the engine's pointer
                        // events, which run the spec's "on" behaviors, on the first chart
                        var first = doc.Charts[0];
                        Hover(first, ck);
                        doc.Runtime.Pointer(first.SpecId, "move", ck.X, ck.Y);
                        doc.Runtime.Pointer(first.SpecId, "down", ck.X, ck.Y, pressed: true);
                        doc.Runtime.Pointer(first.SpecId, "up", ck.X, ck.Y);
                    }
                    // every chart measures once per event, with the clock frozen at "at"
                    Measure(doc);
                    if (Point(e["move"]) is { } mv) foreach (var c in doc.Charts) Hover(c, mv);
                    if (click is { } again) Hover(doc.Charts[0], again); // hover on the new data
                }

                HostEngine.SetClock(time);
                for (var i = 0; i < doc.Charts.Count; i++)
                {
                    var chart = doc.Charts[i];
                    frames.Add(new Frame($"anim.c{i}.t{time}", RenderFrame(chart)));
                    // a globe rotates one measure per validated frame (RotateTo)
                    if (chart.View.CoreCanvas.IsValid && Internals.RotationInFlight(chart.View.CoreEngine)) MeasureNow(chart);
                }
            }
            CheckMeasures(doc);
            return new SuiteResult("anim", frames, null, log);
        }
        catch (Exception ex)
        {
            return new SuiteResult("anim", frames, Message(ex), log);
        }
        finally
        {
            s_measures.Clear();
            doc?.Unload();
            HostEngine.SetClock(-1);
        }
    }

    /// <summary>
    /// steps: the anim suite's clock and frames, with the dynamic test's steps as a host forwards them (StepsSchedule):
    /// pointer input through the chart's own handlers (crosshairs, DataPointerDown, panning, zooming) and the spec's
    /// pointer events, the operations, a reattach, then one measure per chart. A zoom's debounced fit (FitAllOnZoom)
    /// runs 300 ms after the step that zoomed, before that time's frame, and the charts whose update it requested
    /// measure then.
    /// </summary>
    public static SuiteResult Steps(string json, JsonObject schedule, string baseDirectory)
    {
        var frames = new List<Frame>();
        var log = new List<string>();
        HostEngine.SetClock(0);
        SpecDocument? doc = null;
        try
        {
            doc = Open(json, animations: true, baseDirectory);
            foreach (var c in doc.Charts) c.View.Resize(Width, Height);
            Measure(doc);

            long from = (long)schedule["from"]!, to = (long)schedule["to"]!, step = (long)schedule["step"]!;
            var events = schedule["events"]!.AsArray();
            var next = 0;
            var fits = new long?[doc.Charts.Count]; // when each chart's debounced zoom fit runs
            for (var time = from; time <= to; time += step)
            {
                for (var i = 0; i < doc.Charts.Count; i++)
                {
                    if (fits[i] is not { } due || due > time) continue;
                    fits[i] = null;
                    HostEngine.SetClock(due);
                    var calls = doc.Charts.Select(c => Internals.ThrottlerCalls(c.View.CoreEngine, "_updateThrottler")).ToList();
                    Internals.TakeZoomFit(doc.Charts[i].View.CoreEngine)?.Invoke();
                    // the updates the fit requested (its axes' limits, a shared axis' limits in another chart)
                    for (var k = 0; k < doc.Charts.Count; k++)
                        if (Internals.ThrottlerCalls(doc.Charts[k].View.CoreEngine, "_updateThrottler") != calls[k]) MeasureNow(doc.Charts[k]);
                }

                while (next < events.Count && (long)events[next]!["at"]! <= time)
                {
                    var e = events[next++]!;
                    var at = (long)e["at"]!;
                    HostEngine.SetClock(at);
                    var target = e["chart"] is { } ci ? (int)ci : 0;
                    foreach (var g in e["pointer"]!.AsArray())
                        HostPointer(doc, doc.Charts[target], (string)g![0]!, (float)g[1]!, (float)g[2]!, g.AsArray().Count > 3 ? (float)g[3]! : 0);
                    if (Internals.ZoomFitPending(doc.Charts[target].View.CoreEngine)) fits[target] = at + ZoomFitDelay;
                    foreach (var op in e["ops"]!.AsArray())
                    {
                        try { doc.Apply(op!.ToJsonString()); }
                        catch (Exception ex) { log.Add($"t={at} op failed: {Message(ex)}"); }
                    }
                    if (e["reattach"] is not null)
                        foreach (var c in doc.Charts) { c.View.Unload(); c.View.Load(); }
                    Measure(doc);
                }

                HostEngine.SetClock(time);
                for (var i = 0; i < doc.Charts.Count; i++)
                    frames.Add(new Frame($"steps.c{i}.t{time}", RenderFrame(doc.Charts[i])));
            }
            CheckMeasures(doc);
            return new SuiteResult("steps", frames, null, log);
        }
        catch (Exception ex)
        {
            return new SuiteResult("steps", frames, Message(ex), log);
        }
        finally
        {
            s_measures.Clear();
            doc?.Unload();
            HostEngine.SetClock(-1);
        }
    }

    /// <summary>
    /// Pointer input as a host forwards it (the spike's Engine.Pointer, lvc_pointer): the chart's own handler
    /// (InvokePointerMove draws the crosshairs, InvokePointerDown raises DataPointerDown, a pressed move pans or grows a
    /// zooming section, the secondary button starts one), the throttled pipeline the handler asked for run
    /// synchronously (the hover, the panning), then the spec's pointer event, which runs the spec's "on" behaviors.
    /// "drag" is a move with the button down; <paramref name="value"/> is the button of a down or up (2 = secondary),
    /// a wheel step's deltaY or a pinch step's scale. A wheel, a pinch and a leave raise no spec event.
    /// </summary>
    private static void HostPointer(SpecDocument doc, ChartHost chart, string kind, float x, float y, float value)
    {
        var view = chart.View;
        var core = view.CoreEngine;
        var (hover, pan) = (Internals.ThrottlerCalls(core, "_tooltipThrottler"), Internals.ThrottlerCalls(core, "_panningThrottler"));
        switch (kind)
        {
            case "move" or "drag":
                view.PointerMove(x, y);
                break;
            case "down":
                chart.Pressed = true;
                view.PointerDown(x, y, value == 2);
                break;
            case "up":
                chart.Pressed = false;
                view.PointerUp(x, y, value == 2);
                break;
            case "wheel":
                view.Wheel(x, y, value);
                return;
            case "pinch":
                view.Pinch(x, y, value);
                return;
            case "leave":
                view.PointerLeave();
                return;
            default: throw new InvalidOperationException($"unknown gesture '{kind}'");
        }
        // the pipelines the handler asked its throttlers for (a pan, then the hover; one at most in practice)
        if (Internals.ThrottlerCalls(core, "_panningThrottler") != pan) Internals.RunPanning(core);
        if (Internals.ThrottlerCalls(core, "_tooltipThrottler") != hover) Internals.RunHover(core);
        var name = kind == "drag" ? "move" : kind;
#if !LVC_NO_MAP
        if (view is GeoMap) { MapEvents.Pointer(chart, name, x, y, _ => { }); return; }
#endif
        doc.Runtime.Pointer(chart.SpecId, name, x, y, chart.Pressed);
    }

    private static LvcPoint? Point(JsonNode? n) => n is JsonArray a ? new LvcPoint((float)a[0]!, (float)a[1]!) : null;

    /// <summary>An exception as one line (the innermost spec error is the useful part).</summary>
    public static string Message(Exception ex)
    {
        var parts = new List<string>();
        for (var e = ex; e is not null; e = e.InnerException) parts.Add(e.Message);
        return string.Join(" -> ", parts.Distinct());
    }
}
