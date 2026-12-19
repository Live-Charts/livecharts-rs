using System.Diagnostics.CodeAnalysis;
using System.Reflection;
using LiveChartsCore;
using LiveChartsCore.Drawing;
using LiveChartsCore.Kernel;

namespace Oracle;

/// <summary>
/// LiveChartsCore hooks reached by reflection (from the spike's parity Driver): a synchronous pointer move, and the
/// pointer throttlers run synchronously. A live control runs the hover and panning pipelines from throttled timers;
/// the oracle runs them at a fixed point of the schedule.
/// The members are kept for trimming (the NativeAOT build of the oracle gives the same references).
/// </summary>
internal static class Internals
{
    private const BindingFlags Any = BindingFlags.Public | BindingFlags.NonPublic | BindingFlags.Instance | BindingFlags.Static;

    /// <summary>
    /// How a pipeline's task is waited for. The pipelines queue their work to the thread pool (Task.Run): the oracle
    /// waits on a pool thread. A single-threaded wasm host has no thread to wait with (the queue runs only when the
    /// page's event loop gets control back), so it runs the queue itself (hosts/dotnet-wasm).
    /// </summary>
    public static Action<Task> WaitFor { get; set; } = task => task.Wait();
    private static readonly FieldInfo s_pointerPosition = typeof(Chart).GetField("_pointerPosition", Any)!;
    private static readonly FieldInfo s_isPointerIn = typeof(Chart).GetField("_isPointerIn", Any)!;

    /// <summary>The chart's own TooltipThrottlerUnlocked: GeoMapChart hides Chart's with a private one.</summary>
    [UnconditionalSuppressMessage("Trimming", "IL2070", Justification = "the members are kept by DynamicDependency on MovePointer")]
    [UnconditionalSuppressMessage("Trimming", "IL2075", Justification = "the members are kept by DynamicDependency on MovePointer")]
    private static MethodInfo TooltipPipeline(Type type)
    {
        for (var t = type; t is not null; t = t.BaseType)
            if (t.GetMethod("TooltipThrottlerUnlocked", Any | BindingFlags.DeclaredOnly, Type.EmptyTypes) is { } m) return m;
        throw new MissingMethodException(type.Name, "TooltipThrottlerUnlocked");
    }

    /// <summary>Moves the pointer and runs the hover pipeline synchronously (what the tooltip throttler does).</summary>
    [DynamicDependency("_pointerPosition", typeof(Chart))]
    [DynamicDependency("_isPointerIn", typeof(Chart))]
    [DynamicDependency("TooltipThrottlerUnlocked", typeof(Chart))]
    [DynamicDependency("TooltipThrottlerUnlocked", typeof(GeoMapChart))]
    [UnconditionalSuppressMessage("Trimming", "IL2075", Justification = "the members are kept by DynamicDependency")]
    public static void MovePointer(Chart chart, LvcPoint point)
    {
        s_pointerPosition.SetValue(chart, point);
        s_isPointerIn.SetValue(chart, true);
        WaitFor((Task)TooltipPipeline(chart.GetType()).Invoke(chart, null)!);
    }

    private static readonly FieldInfo s_isPanning = typeof(Chart).GetField("_isPanning", Any)!;

    /// <summary>The chart's own PanningThrottlerUnlocked (GeoMapChart overrides Chart's).</summary>
    [UnconditionalSuppressMessage("Trimming", "IL2070", Justification = "the members are kept by DynamicDependency on PushOutPointerThrottlers")]
    [UnconditionalSuppressMessage("Trimming", "IL2075", Justification = "the members are kept by DynamicDependency on PushOutPointerThrottlers")]
    private static MethodInfo PanningPipeline(Type type)
    {
        for (var t = type; t is not null; t = t.BaseType)
            if (t.GetMethod("PanningThrottlerUnlocked", Any | BindingFlags.DeclaredOnly, Type.EmptyTypes) is { } m) return m;
        throw new MissingMethodException(type.Name, "PanningThrottlerUnlocked");
    }

    /// <summary>
    /// The pointer handlers (InvokePointerMove, InvokePointerDown) call the tooltip and panning throttlers, which run
    /// their pipeline 50 (30) ms of real time later on a pool thread, at whatever the controlled clock is then. Pushed
    /// out to a day, they never run: the driver runs each pipeline synchronously where the throttler would
    /// (<see cref="RunHover"/>, <see cref="RunPanning"/>), as it measures where the update throttler would.
    /// </summary>
    [DynamicDependency("_tooltipThrottler", typeof(Chart))]
    [DynamicDependency("_panningThrottler", typeof(Chart))]
    [UnconditionalSuppressMessage("Trimming", "IL2075", Justification = "the members are kept by DynamicDependency")]
    public static void PushOutPointerThrottlers(Chart chart)
    {
        foreach (var name in new[] { "_tooltipThrottler", "_panningThrottler" })
            ((ActionThrottler)typeof(Chart).GetField(name, Any)!.GetValue(chart)!).ThrottlerTimeSpan = TimeSpan.FromDays(1);
    }

    /// <summary>The hover pipeline, synchronously, at the chart's last pointer position (the tooltip throttler).</summary>
    public static void RunHover(Chart chart) => WaitFor((Task)TooltipPipeline(chart.GetType()).Invoke(chart, null)!);

    /// <summary>The panning pipeline, synchronously (the panning throttler).</summary>
    [DynamicDependency("PanningThrottlerUnlocked", typeof(Chart))]
    [DynamicDependency("PanningThrottlerUnlocked", typeof(GeoMapChart))]
    public static void RunPanning(Chart chart) => WaitFor((Task)PanningPipeline(chart.GetType()).Invoke(chart, null)!);

    /// <summary>The pointer is down and has moved past the pan threshold (Chart._isPanning).</summary>
    [DynamicDependency("_isPanning", typeof(Chart))]
    public static bool IsPanning(Chart chart) => (bool)s_isPanning.GetValue(chart)!;

    /// <summary>How many times the chart's update, tooltip or panning throttler was called (ActionThrottler.Calls):
    /// the driver runs a pipeline only when the handler asked its throttler for it.</summary>
    [DynamicDependency("_updateThrottler", typeof(Chart))]
    [DynamicDependency("Calls", typeof(ActionThrottler))]
    [UnconditionalSuppressMessage("Trimming", "IL2075", Justification = "the members are kept by DynamicDependency")]
    public static int ThrottlerCalls(Chart chart, string throttler)
    {
        var t = (ActionThrottler)typeof(Chart).GetField(throttler, Any)!.GetValue(chart)!;
        return (int)typeof(ActionThrottler).GetProperty("Calls", Any)!.GetValue(t)!;
    }

    private static readonly FieldInfo s_zoomDebouncer = typeof(CartesianChartEngine).GetField("_zoommingDebouncer", Any)!;

    /// <summary>
    /// CartesianChartEngine.Zoom debounces FitAllOnZoom: an ActionDebouncer runs it 300 ms of real time after the last
    /// zoom, on a pool thread, at whatever the controlled clock is then. The chart gets a debouncer whose timer waits a
    /// day, so it never fires; the driver takes the pending action (<see cref="TakeZoomFit"/>) and runs it 300 ms
    /// later on the controlled clock, where the timer would.
    /// </summary>
    [DynamicDependency("_zoommingDebouncer", typeof(CartesianChartEngine))]
    [DynamicDependency(DynamicallyAccessedMemberTypes.PublicConstructors | DynamicallyAccessedMemberTypes.NonPublicFields,
        "LiveChartsCore.Kernel.ActionDebouncer", "LiveChartsCore")]
    [UnconditionalSuppressMessage("Trimming", "IL2072", Justification = "the debouncer's constructor is public")]
    public static void PushOutZoomDebouncer(Chart chart)
    {
        if (chart is not CartesianChartEngine) return;
        var type = s_zoomDebouncer.FieldType;
        s_zoomDebouncer.SetValue(chart, Activator.CreateInstance(type, TimeSpan.FromDays(1)));
    }

    /// <summary>The zoom's debounced action (FitAllOnZoom) when one waits, taken out of the debouncer; null otherwise.</summary>
    [UnconditionalSuppressMessage("Trimming", "IL2075", Justification = "the debouncer's members are kept by DynamicDependency on PushOutZoomDebouncer")]
    public static Action? TakeZoomFit(Chart chart)
    {
        if (chart is not CartesianChartEngine) return null;
        var debouncer = s_zoomDebouncer.GetValue(chart)!;
        var pending = debouncer.GetType().GetField("_pending", Any)!;
        var action = (Action?)pending.GetValue(debouncer);
        pending.SetValue(debouncer, null);
        return action;
    }

    /// <summary>Whether the zoom's debounced action (FitAllOnZoom) waits.</summary>
    [UnconditionalSuppressMessage("Trimming", "IL2075", Justification = "the debouncer's members are kept by DynamicDependency on PushOutZoomDebouncer")]
    public static bool ZoomFitPending(Chart chart)
    {
        if (chart is not CartesianChartEngine) return false;
        var debouncer = s_zoomDebouncer.GetValue(chart)!;
        return debouncer.GetType().GetField("_pending", Any)!.GetValue(debouncer) is not null;
    }

    /// <summary>
    /// A map's forced updates (Update with Throttling = false: CenterLongitude, CenterLatitude, ZoomLevel, RotateTo,
    /// and a validated frame while the globe still rotates) skip the throttle: ActionThrottler.ForceCall measures at
    /// once on a pool thread, at whatever the controlled clock is then. The map gets an update throttler whose
    /// action does nothing, so a map measures only when the driver measures it: once after the load, once per
    /// event, and once after every validated frame while a RotateTo is in flight (what OnCanvasValidatedForRotation
    /// asks for). The driver measures through the view (SourceGenDrawnView.MeasureNow), not the throttler.
    /// </summary>
    [DynamicDependency("_updateThrottler", typeof(Chart))]
    [UnconditionalSuppressMessage("Trimming", "IL2075", Justification = "the members are kept by DynamicDependency")]
    public static void DropForcedUpdates(Chart chart)
    {
        if (chart is not GeoMapChart) return;
        typeof(Chart).GetField("_updateThrottler", Any)!
            .SetValue(chart, new ActionThrottler(() => Task.CompletedTask, TimeSpan.FromDays(1)));
    }

    /// <summary>A globe's RotateTo is still in flight: a live control measures again after every validated frame.</summary>
    [DynamicDependency("_rotation", typeof(GeoMapChart))]
    public static bool RotationInFlight(Chart chart) =>
        chart is GeoMapChart map && typeof(GeoMapChart).GetField("_rotation", Any)!.GetValue(map) is Animatable { IsValid: false };
}
