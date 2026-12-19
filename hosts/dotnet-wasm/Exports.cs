using System.Diagnostics;
using System.Runtime.CompilerServices;
using System.Runtime.InteropServices;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;
using LiveChartsCore.Kernel.Sketches;
using LvcEngine;
using SkiaSharp.Recording;

[assembly: DisableRuntimeMarshalling]

namespace LiveChartsWasm;

/// <summary>
/// The wasm exports: the Rust wasm build's ABI (crates/livecharts-wasm/src/lib.rs), function for function, over
/// LiveCharts itself (the oracle's engine host, oracle/Host). Strings cross as UTF-16 pointer + length; what a call
/// returns besides its status waits in out-buffers the page reads by pointer (lvc_text, lvc_buffer,
/// lvc_pending_list). A failed call returns -1 with the message in lvc_text.
///
/// Updates are driven by the page, as for the Rust build: LiveCharts' update throttle is pushed out of the way (an
/// update request only counts as pending), the page measures a chart 50 ms after its request (lvc_pending,
/// lvc_run_update), and the pointer pipelines that LiveCharts runs on timers (the hover, the panning) run inside
/// lvc_pointer, as the oracle's driver runs them (oracle/Oracle/Conformance.cs, HostPointer).
/// </summary>
public static unsafe class Exports
{
    private sealed class Doc(int id)
    {
        public int Id { get; } = id;
        public SpecDocument Spec { get; set; } = null!;
        public List<Chart> Charts { get; } = [];
        public List<string> Events { get; } = [];
    }

    private sealed class Chart(int handle, ChartHost host, Doc doc)
    {
        public int Handle { get; } = handle;
        public ChartHost Host { get; } = host;
        public Doc Doc { get; } = doc;
        /// <summary>The update throttler's calls when the last measure started: more calls = an update pending.</summary>
        public int MeasuredCalls { get; set; }
        public double MeasureMs { get; set; }
        public int MeasureCount { get; set; }
    }

    private static readonly Dictionary<int, Doc> s_docs = [];
    private static readonly Dictionary<int, Chart> s_charts = [];
    private static readonly CommandBuffer s_recorder = new();
    private static int s_nextDoc = 1, s_nextChart = 1;
    private static bool s_initialized;

    // out-buffers in native memory (the GC never moves them)
    private static char* s_text;
    private static int s_textLength, s_textCapacity;
    private static float* s_frame;
    private static int s_frameCapacity;
    private static int* s_pending;
    private static int s_pendingCapacity;

    // what a fatal error leaves for the page (lvc_panic_*); managed exceptions are caught in every export instead
    private const int PanicCapacity = 1024;
    private static readonly char* s_panicText = (char*)NativeMemory.AllocZeroed(PanicCapacity * sizeof(char));

    // ------------------------------------------------------------------------------------------ out-buffers

    private static int SetText(string s)
    {
        if (s.Length > s_textCapacity)
        {
            s_textCapacity = Math.Max(s.Length, s_textCapacity * 2);
            s_text = (char*)NativeMemory.Realloc(s_text, (nuint)(s_textCapacity * sizeof(char)));
        }
        s.AsSpan().CopyTo(new Span<char>(s_text, s.Length));
        s_textLength = s.Length;
        return s.Length;
    }

    private static int Fail(Exception ex)
    {
        SetText(Message(ex));
        return -1;
    }

    private static int Fail(string message)
    {
        SetText(message);
        return -1;
    }

    /// <summary>An exception as one line (the oracle's Conformance.Message: the innermost spec error is the useful part).</summary>
    private static string Message(Exception ex)
    {
        var parts = new List<string>();
        for (var e = ex; e is not null; e = e.InnerException) parts.Add(e.Message);
        return string.Join(" -> ", parts.Distinct());
    }

    private static string Read(char* p, int n) => n <= 0 || p is null ? "" : new string(p, 0, n);

    private static Chart ChartOf(int h) =>
        s_charts.TryGetValue(h, out var c) ? c : throw new InvalidOperationException($"no chart {h}");

    private static Doc DocOf(int d) =>
        s_docs.TryGetValue(d, out var doc) ? doc : throw new InvalidOperationException($"no document {d}");

    // ------------------------------------------------------------------------------------------ panics

    [UnmanagedCallersOnly(EntryPoint = "lvc_panic_text")]
    public static nint PanicText() => (nint)s_panicText;

    [UnmanagedCallersOnly(EntryPoint = "lvc_panic_length")]
    public static int PanicLength() => -1;

    [UnmanagedCallersOnly(EntryPoint = "lvc_panic_capacity")]
    public static int PanicCapacityExport() => PanicCapacity;

    // ------------------------------------------------------------------------------------------ memory

    [UnmanagedCallersOnly(EntryPoint = "lvc_alloc")]
    public static nint Alloc(int bytes) => (nint)NativeMemory.Alloc((nuint)Math.Max(bytes, 1));

    [UnmanagedCallersOnly(EntryPoint = "lvc_free")]
    public static void Free(nint p)
    {
        if (p != 0) NativeMemory.Free((void*)p);
    }

    [UnmanagedCallersOnly(EntryPoint = "lvc_text")]
    public static nint Text() => (nint)s_text;

    [UnmanagedCallersOnly(EntryPoint = "lvc_text_length")]
    public static int TextLength() => s_textLength;

    // ------------------------------------------------------------------------------------------ the thread pool

    /// <summary>
    /// Runs the thread pool's queue until <paramref name="task"/> completes. LiveCharts queues its pointer pipelines
    /// (Task.Run); on single-threaded wasm the queue runs only when the page's event loop gets control back, after the
    /// export returned, so waiting for the task would never end. The page's later turn finds the queue empty.
    /// </summary>
    private static void RunQueue(Task task)
    {
        for (var i = 0; !task.IsCompleted && i < 10_000; i++) Dispatch(null);
        if (!task.IsCompleted) throw new InvalidOperationException("a pointer pipeline did not complete");
        task.GetAwaiter().GetResult();
    }

    /// <summary>ThreadPoolWorkQueue.Dispatch: what the thread pool runs when the page's event loop calls it.</summary>
    [UnsafeAccessor(UnsafeAccessorKind.StaticMethod, Name = "Dispatch")]
    private static extern bool Dispatch([UnsafeAccessorType("System.Threading.ThreadPoolWorkQueue, System.Private.CoreLib")] object? queue);

    // ------------------------------------------------------------------------------------------ documents

    private static void Init()
    {
        if (s_initialized) return;
        s_initialized = true;
        HostEngine.Init(new JsTextBackend());
        // the pointer pipelines run inside the call that asked for them (lvc_pointer, lvc_test_hover)
        Oracle.Internals.WaitFor = RunQueue;
        // the update throttle: an update request only counts as pending, the page measures (lvc_run_update)
        LiveChartsCore.LiveCharts.DefaultSettings.UpdateThrottlingTimeout = TimeSpan.FromDays(1);
    }

    /// <summary>A GeoJSON map for the specs loaded from now on, under the path a spec's activeMap "source" names it
    /// by; "world" is the map a map chart shows when it names none.</summary>
    [UnmanagedCallersOnly(EntryPoint = "lvc_file")]
    public static int File(char* p, int pn, char* c, int cn)
    {
        try
        {
            var (path, content) = (Read(p, pn), Read(c, cn));
            using (var json = JsonDocument.Parse(content))
                if (json.RootElement.ValueKind != JsonValueKind.Object ||
                    !json.RootElement.TryGetProperty("type", out var type) || type.GetString() != "FeatureCollection")
                    return Fail($"'{path}' is not a GeoJSON feature collection");
            HostEngine.AddFile(path, content);
            if (path == "world") HostEngine.AddFile(SpecDocument.WorldMapFile, content);
            return 0;
        }
        catch (Exception ex) { return Fail(ex); }
    }

    [UnmanagedCallersOnly(EntryPoint = "lvc_load")]
    public static int Load(char* p, int n, int flags)
    {
        try
        {
            Init();
            var doc = new Doc(s_nextDoc++);
            doc.Spec = SpecDocument.Load(doc.Id, Read(p, n), animations: (flags & 1) == 0,
                (_, e) => doc.Events.Add(e.ToJsonString()),
                view =>
                {
                    // the timers a live control runs, pushed out: the page and lvc_pointer run them (the oracle's Open)
                    if (view is IChartView chart) chart.UpdaterThrottler = TimeSpan.FromDays(1);
                    Oracle.Internals.PushOutPointerThrottlers(view.CoreEngine);
                    Oracle.Internals.PushOutZoomDebouncer(view.CoreEngine);
                },
                view => Oracle.Internals.DropForcedUpdates(view.CoreEngine));
            foreach (var host in doc.Spec.Charts)
            {
                var chart = new Chart(s_nextChart++, host, doc);
                doc.Charts.Add(chart);
                s_charts[chart.Handle] = chart;
            }
            s_docs[doc.Id] = doc;
            return doc.Id;
        }
        catch (Exception ex) { return Fail(ex); }
    }

    [UnmanagedCallersOnly(EntryPoint = "lvc_chart_count")]
    public static int ChartCount(int d)
    {
        try { return DocOf(d).Charts.Count; }
        catch (Exception ex) { return Fail(ex); }
    }

    [UnmanagedCallersOnly(EntryPoint = "lvc_chart")]
    public static int ChartAt(int d, int index)
    {
        try
        {
            var doc = DocOf(d);
            return index >= 0 && index < doc.Charts.Count ? doc.Charts[index].Handle : Fail($"no chart {index}");
        }
        catch (Exception ex) { return Fail(ex); }
    }

    [UnmanagedCallersOnly(EntryPoint = "lvc_chart_id")]
    public static int ChartId(int h)
    {
        try { return SetText(ChartOf(h).Host.SpecId); }
        catch (Exception ex) { return Fail(ex); }
    }

    [UnmanagedCallersOnly(EntryPoint = "lvc_resize")]
    public static int Resize(int h, float w, float hh)
    {
        try
        {
            ChartOf(h).Host.View.Resize(w, hh);
            return 0;
        }
        catch (Exception ex) { return Fail(ex); }
    }

    [UnmanagedCallersOnly(EntryPoint = "lvc_frame")]
    public static int Frame(int h)
    {
        try
        {
            var chart = ChartOf(h);
            var view = chart.Host.View;
            var n = 0;
            if (view.RenderFrame(s_recorder))
            {
                var floats = s_recorder.Span;
                if (floats.Length > s_frameCapacity)
                {
                    s_frameCapacity = Math.Max(floats.Length, s_frameCapacity * 2);
                    s_frame = (float*)NativeMemory.Realloc(s_frame, (nuint)(s_frameCapacity * sizeof(float)));
                }
                floats.CopyTo(new Span<float>(s_frame, floats.Length));
                n = floats.Length;
            }
            // a globe rotates one measure per validated frame (RotateTo's forced update)
            if (view.CoreCanvas.IsValid && Oracle.Internals.RotationInFlight(view.CoreEngine)) Measure(chart);
            return n;
        }
        catch (Exception ex) { return Fail(ex); }
    }

    [UnmanagedCallersOnly(EntryPoint = "lvc_buffer")]
    public static nint Buffer() => (nint)s_frame;

    /// <summary>Pointer input: kind 0 move, 1 down, 2 up, 3 leave, 4 wheel, 5 pinch; v the button of a down or an up
    /// (2 = secondary), a wheel's deltaY, a pinch's scale.</summary>
    [UnmanagedCallersOnly(EntryPoint = "lvc_pointer")]
    public static int Pointer(int h, int kind, float x, float y, float v)
    {
        try
        {
            var chart = ChartOf(h);
            HostPointer(chart, kind, x, y, v);
            return 0;
        }
        catch (Exception ex) { return Fail(ex); }
    }

    /// <summary>The oracle's HostPointer: the chart's own handler, the throttled pipeline it asked for run at once
    /// (the panning, then the hover), then the spec's pointer event (its "on" behaviors).</summary>
    private static void HostPointer(Chart chart, int kind, float x, float y, float value)
    {
        var host = chart.Host;
        var view = host.View;
        var core = view.CoreEngine;
        var (hover, pan) = (Oracle.Internals.ThrottlerCalls(core, "_tooltipThrottler"), Oracle.Internals.ThrottlerCalls(core, "_panningThrottler"));
        string name;
        switch (kind)
        {
            case 0:
                view.PointerMove(x, y);
                name = "move";
                break;
            case 1:
                host.Pressed = true;
                view.PointerDown(x, y, value == 2);
                name = "down";
                break;
            case 2:
                host.Pressed = false;
                view.PointerUp(x, y, value == 2);
                name = "up";
                break;
            case 3:
                view.PointerLeave();
                return;
            case 4:
                view.Wheel(x, y, value);
                return;
            case 5:
                view.Pinch(x, y, value);
                return;
            default:
                throw new InvalidOperationException($"unknown pointer kind {kind}");
        }
        if (Oracle.Internals.ThrottlerCalls(core, "_panningThrottler") != pan) Oracle.Internals.RunPanning(core);
        if (Oracle.Internals.ThrottlerCalls(core, "_tooltipThrottler") != hover) Oracle.Internals.RunHover(core);
        if (view is GeoMap) { MapEvents.Pointer(host, name, x, y, e => chart.Doc.Events.Add(e.ToJsonString())); return; }
        chart.Doc.Spec.Runtime.Pointer(host.SpecId, name, x, y, host.Pressed);
    }

    /// <summary>Update operations (one or an array): {"ok": true, "result": the last one's result} or {"ok": false,
    /// "error": message} in the text buffer; returns its length.</summary>
    [UnmanagedCallersOnly(EntryPoint = "lvc_apply")]
    public static int Apply(int d, char* p, int n)
    {
        JsonObject result;
        try
        {
            result = new JsonObject { ["ok"] = true, ["result"] = DocOf(d).Spec.Apply(Read(p, n)) };
        }
        catch (Exception ex)
        {
            result = new JsonObject { ["ok"] = false, ["error"] = Message(ex) };
        }
        return SetText(result.ToJsonString());
    }

    /// <summary>The document's events since the last call, oldest first, as a JSON array in the text buffer.</summary>
    [UnmanagedCallersOnly(EntryPoint = "lvc_events")]
    public static int Events(int d)
    {
        try
        {
            var doc = DocOf(d);
            var s = new StringBuilder("[");
            for (var i = 0; i < doc.Events.Count; i++)
            {
                if (i > 0) s.Append(',');
                s.Append(doc.Events[i]);
            }
            doc.Events.Clear();
            return SetText(s.Append(']').ToString());
        }
        catch (Exception ex) { return Fail(ex); }
    }

    [UnmanagedCallersOnly(EntryPoint = "lvc_remove")]
    public static int Remove(int d)
    {
        try
        {
            RemoveDoc(DocOf(d));
            return 0;
        }
        catch (Exception ex) { return Fail(ex); }
    }

    private static void RemoveDoc(Doc doc)
    {
        s_docs.Remove(doc.Id);
        foreach (var c in doc.Charts) s_charts.Remove(c.Handle);
        doc.Spec.Unload();
    }

    /// <summary>LiveCharts' animation clock: ms &gt;= 0 freezes it there, -1 = real time.</summary>
    [UnmanagedCallersOnly(EntryPoint = "lvc_clock")]
    public static int Clock(double ms)
    {
        try
        {
            HostEngine.SetClock(ms);
            return 0;
        }
        catch (Exception ex) { return Fail(ex); }
    }

    private static int UpdateCalls(Chart chart) => Oracle.Internals.ThrottlerCalls(chart.Host.View.CoreEngine, "_updateThrottler");

    private static void Measure(Chart chart)
    {
        chart.MeasuredCalls = UpdateCalls(chart);
        chart.Host.View.MeasureNow();
    }

    /// <summary>MeasureNow.</summary>
    [UnmanagedCallersOnly(EntryPoint = "lvc_measure")]
    public static int MeasureExport(int h)
    {
        try
        {
            Measure(ChartOf(h));
            return 0;
        }
        catch (Exception ex) { return Fail(ex); }
    }

    /// <summary>The zoom's debounced fit (the page calls it 300 ms after the last wheel or pinch on the chart).</summary>
    [UnmanagedCallersOnly(EntryPoint = "lvc_zoom_fit")]
    public static int ZoomFit(int h)
    {
        try
        {
            Oracle.Internals.TakeZoomFit(ChartOf(h).Host.View.CoreEngine)?.Invoke();
            return 0;
        }
        catch (Exception ex) { return Fail(ex); }
    }

    [UnmanagedCallersOnly(EntryPoint = "lvc_zoom_fit_pending")]
    public static int ZoomFitPending(int h)
    {
        try { return Oracle.Internals.ZoomFitPending(ChartOf(h).Host.View.CoreEngine) ? 1 : 0; }
        catch (Exception ex) { return Fail(ex); }
    }

    /// <summary>The chart's view left the page (Chart.Unload).</summary>
    [UnmanagedCallersOnly(EntryPoint = "lvc_detach")]
    public static int Detach(int h)
    {
        try
        {
            ChartOf(h).Host.View.Unload();
            return 0;
        }
        catch (Exception ex) { return Fail(ex); }
    }

    /// <summary>The chart's view is in the page again (Chart.Load): an update is requested.</summary>
    [UnmanagedCallersOnly(EntryPoint = "lvc_attach")]
    public static int Attach(int h)
    {
        try
        {
            ChartOf(h).Host.View.Load();
            return 0;
        }
        catch (Exception ex) { return Fail(ex); }
    }

    /// <summary>The update throttler's action (the page calls it 50 ms after the first update request): measures
    /// when an update is pending, counted as a UI-thread call.</summary>
    [UnmanagedCallersOnly(EntryPoint = "lvc_run_update")]
    public static int RunUpdate(int h)
    {
        try
        {
            var chart = ChartOf(h);
            var start = Stopwatch.GetTimestamp();
            if (UpdateCalls(chart) != chart.MeasuredCalls) Measure(chart);
            chart.MeasureMs += Stopwatch.GetElapsedTime(start).TotalMilliseconds;
            chart.MeasureCount++;
            return 0;
        }
        catch (Exception ex) { return Fail(ex); }
    }

    /// <summary>Charts with an update pending: their handles at lvc_pending_list(); returns the count.</summary>
    [UnmanagedCallersOnly(EntryPoint = "lvc_pending")]
    public static int Pending()
    {
        try
        {
            var list = new List<int>();
            foreach (var c in s_charts.Values)
                if (UpdateCalls(c) != c.MeasuredCalls) list.Add(c.Handle);
            if (list.Count > s_pendingCapacity)
            {
                s_pendingCapacity = Math.Max(list.Count, s_pendingCapacity * 2);
                s_pending = (int*)NativeMemory.Realloc(s_pending, (nuint)(s_pendingCapacity * sizeof(int)));
            }
            for (var i = 0; i < list.Count; i++) s_pending[i] = list[i];
            return list.Count;
        }
        catch (Exception ex) { return Fail(ex); }
    }

    [UnmanagedCallersOnly(EntryPoint = "lvc_pending_list")]
    public static nint PendingList() => (nint)s_pending;

    [UnmanagedCallersOnly(EntryPoint = "lvc_measure_ms")]
    public static double MeasureMs(int h) => s_charts.TryGetValue(h, out var c) ? c.MeasureMs : -1;

    [UnmanagedCallersOnly(EntryPoint = "lvc_measure_count")]
    public static int MeasureCount(int h) => s_charts.TryGetValue(h, out var c) ? c.MeasureCount : -1;

    [UnmanagedCallersOnly(EntryPoint = "lvc_measures")]
    public static int Measures(int h) => s_charts.TryGetValue(h, out var c) ? c.Host.View.Measures : -1;

#if LVC_CONFORMANCE
    // ------------------------------------------------------------------------------------------ conformance

    // Test-only exports (-p:LvcConformance=true), the Rust build's feature "conformance": what the conformance driver
    // calls besides the host's exports (packages/livecharts-web/test/conformance.mjs). Not in the shipped build.

    /// <summary>Drops every document and chart, keeps the host and the files; the clock goes back to real time.</summary>
    [UnmanagedCallersOnly(EntryPoint = "lvc_test_reset")]
    public static int TestReset()
    {
        try
        {
            foreach (var doc in s_docs.Values.ToList()) RemoveDoc(doc);
            HostEngine.SetClock(-1);
            return 0;
        }
        catch (Exception ex) { return Fail(ex); }
    }

    /// <summary>How many updates were requested for the chart so far (the update throttler's calls).</summary>
    [UnmanagedCallersOnly(EntryPoint = "lvc_test_update_requests")]
    public static int TestUpdateRequests(int h)
    {
        try { return UpdateCalls(ChartOf(h)) & 0x7fffffff; }
        catch (Exception ex) { return Fail(ex); }
    }

    /// <summary>The hover pipeline at a position without the chart's pointer handler (Internals.MovePointer).</summary>
    [UnmanagedCallersOnly(EntryPoint = "lvc_test_hover")]
    public static int TestHover(int h, float x, float y)
    {
        try
        {
            Oracle.Internals.MovePointer(ChartOf(h).Host.View.CoreEngine, new LiveChartsCore.Drawing.LvcPoint(x, y));
            return 0;
        }
        catch (Exception ex) { return Fail(ex); }
    }

    /// <summary>The spec's pointer event alone (Runtime.Pointer): kind 0 move, 1 down, 2 up.</summary>
    [UnmanagedCallersOnly(EntryPoint = "lvc_test_pointer_event")]
    public static int TestPointerEvent(int h, int kind, float x, float y, int pressed)
    {
        try
        {
            var chart = ChartOf(h);
            var name = kind switch { 0 => "move", 1 => "down", _ => "up" };
            chart.Doc.Spec.Runtime.Pointer(chart.Host.SpecId, name, x, y, pressed != 0);
            return 0;
        }
        catch (Exception ex) { return Fail(ex); }
    }

    /// <summary>One row of the tight-bounds table: -2 when the path is invalid, else whether GetTightBounds
    /// succeeded (1 or 0), with the four bounds at lvc_buffer.</summary>
    [UnmanagedCallersOnly(EntryPoint = "lvc_test_tight_bounds")]
    public static int TestTightBounds(char* p, int n)
    {
        try
        {
            var path = SkiaSharp.SKPath.ParseSvgPathData(Read(p, n));
            if (path is null) return -2;
            var ok = path.GetTightBounds(out var r);
            if (s_frameCapacity < 4)
            {
                s_frameCapacity = 4;
                s_frame = (float*)NativeMemory.Realloc(s_frame, 4 * sizeof(float));
            }
            (s_frame[0], s_frame[1], s_frame[2], s_frame[3]) = (r.Left, r.Top, r.Right, r.Bottom);
            return ok ? 1 : 0;
        }
        catch (Exception ex) { return Fail(ex); }
    }
#endif
}
