using System.Text;
using LiveChartsCore;
using LiveChartsCore.Motion;
using LiveChartsCore.SkiaSharpView;
using LiveChartsGeneratedCode;
using LiveChartsSpec;
using SkiaSharp;
using SkiaSharp.Recording;

namespace LvcEngine;

/// <summary>
/// The process-wide setup of the engine host (the spike's browser engine, LvcEngine.Engine, without its wasm exports):
/// the text backend, LiveCharts' defaults, the reflection-free loader and its host keys, the files a spec refers to,
/// and LiveCharts' animation clock.
/// </summary>
public static class HostEngine
{
    private static readonly Dictionary<string, string> s_files = [];
    private static bool s_initialized;

    /// <summary>Text backend, loader switches and host accessors; runs once, before the first chart.</summary>
    public static void Init(ITextBackend textBackend)
    {
        SkiaSharp.Recording.TextBackend.Current = textBackend;
        if (s_initialized) return;
        s_initialized = true;

        // LiveCharts' SkiaSharp setup (provider, theme, mappers): before any control exists, because a control's
        // generated static fields read the provider before SourceGenDrawnView's static constructor would run
        LiveCharts.Configure(settings => settings.UseDefaults());

        // the generated table only, as the NativeAOT/wasm engines run the loader
        Reflect.AllowReflection = false;

        // the chart controls' own keys: "background" (SKColor, as the in-memory charts) and "margin" (host layout:
        // accepted and ignored here); LiveCharts keys come from the chart-view interfaces
        var hostKeys = new TypeAccessors(typeof(SourceGenDrawnView),
        [
            new Property("Background", typeof(SKColor), (o, v) => ((SourceGenDrawnView)o).Background = v is SKColor c ? c : SKColors.Empty, o => ((SourceGenDrawnView)o).Background),
            new Property("Margin", typeof(object), (_, _) => { }, null),
        ]);
        Reflect.HostTypes = t => t == typeof(SourceGenDrawnView) ? hostKeys : null;

        // files a spec refers to ("source"): the ones given by the host, else relative to the spec's folder
        var byPath = SpecResources.Open;
        SpecResources.Open = path => TryOpenFile(path) ?? byPath(path);
    }

    /// <summary>Gives the engine a file a spec refers to.</summary>
    public static void AddFile(string path, string content) => s_files[path] = content;

    /// <summary>A file the host provided, or null.</summary>
    public static Stream? TryOpenFile(string path) =>
        s_files.TryGetValue(path, out var content) ? new MemoryStream(Encoding.UTF8.GetBytes(content)) : null;

    /// <summary>
    /// The animation clock (CoreMotionCanvas.DebugElapsedMilliseconds): <paramref name="ms"/> &gt;= 0 freezes it there,
    /// -1 = real time. While it is controlled, measures are not gated on painted frames (CoreMotionCanvas.IsTesting),
    /// as in the spike's browser engine (lvc_clock), and the expressions' now() reads it.
    /// </summary>
    public static void SetClock(double ms)
    {
        var controlled = ms >= 0 && !double.IsNaN(ms);
        CoreMotionCanvas.DebugElapsedMilliseconds = controlled ? (long)ms : -1;
        CoreMotionCanvas.IsTesting = controlled;
        // the expressions' now() reads the controlled clock too
        Expr.ControlledClock = controlled ? () => CoreMotionCanvas.ElapsedMilliseconds : null;
    }
}
