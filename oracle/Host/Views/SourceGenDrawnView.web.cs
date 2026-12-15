using LiveChartsCore;
using LiveChartsCore.Drawing;
using LiveChartsCore.Kernel.Sketches;
using LiveChartsCore.Motion;
using LiveChartsCore.SkiaSharpView;
using LiveChartsCore.SkiaSharpView.Drawing;
using SkiaSharp;
using SkiaSharp.Recording;

namespace LiveChartsGeneratedCode;

/// <summary>
/// The platform half every chart control of the browser engine shares (the shared and generated halves are linked
/// from src/skiasharp/_Shared, as the Eto/WinForms views do). There is no UI framework: the page owns the canvas,
/// tells the engine its size (CSS pixels) and pointer input, and asks for frames from requestAnimationFrame.
/// A frame is SkiaSharpView drawing with <see cref="SkiaSharpDrawingContext"/> on the recording SKCanvas
/// (buffer v2, spec/BUFFER.md). Animations run on LiveCharts' real clock (a Stopwatch). LvcEngine.HostEngine.Init
/// configures LiveCharts (UseDefaults) before the first control.
/// </summary>
public abstract partial class SourceGenDrawnView
{
    protected SourceGenDrawnView() { }

    /// <inheritdoc cref="IDrawnView.CoreCanvas" />
    public CoreMotionCanvas CoreCanvas { get; } = new();

    /// <summary>Size in CSS pixels (the page scales its 2D context by devicePixelRatio).</summary>
    public float Width { get; private set; } = 900;

    /// <inheritdoc cref="Width" />
    public float Height { get; private set; } = 600;

    /// <inheritdoc cref="IDrawnView.ControlSize" />
    public LvcSize ControlSize => new(Width, Height);

    public bool DesignerMode => false;

    public bool IsDarkMode => false;

    /// <summary>The chart's background ("background" in the spec); empty = the theme's.</summary>
    public SKColor Background { get; set; } = SKColors.Empty;

    /// <summary>Total time in measure passes (the engine queues them to the "UI thread") and how many ran.</summary>
    public double MeasureMs { get; private set; }

    public int MeasureCount { get; private set; }

    /// <summary>The page has one thread: the engine's continuations already run on it.</summary>
    public void InvokeOnUIThread(Action action)
    {
        var start = System.Diagnostics.Stopwatch.GetTimestamp();
        Running++;
        try { action(); }
        finally { Running--; }
        MeasureMs += System.Diagnostics.Stopwatch.GetElapsedTime(start).TotalMilliseconds;
        MeasureCount++;
    }

    /// <summary>UI-thread calls in progress (a .NET host, HostCheck, runs them on pool threads; the page never sees
    /// one in progress, it has one thread).</summary>
    public int Running { get; private set; }

    /// <summary>Animations off: every frame is the final state (CoreMotionCanvas.DisableAnimations).</summary>
    public bool AnimationsDisabled
    {
        get => CoreCanvas.DisableAnimations;
        set => CoreCanvas.DisableAnimations = value;
    }

    /// <summary>The chart's core (cartesian, pie... or the map's GeoMapChart).</summary>
    protected abstract Chart Core { get; }

    /// <summary>The chart's core, for the oracle's driver (pointer pipeline, rotation state).</summary>
    public Chart CoreEngine => Core;

    /// <summary>The color the frame starts with: the chart's background, else the theme's (maps: as set).</summary>
    protected virtual SKColor ClearColor =>
        Background != SKColors.Empty ? Background : Core.GetTheme().VirtualBackroundColor.AsSKColor();

    public void Load()
    {
        if (!_counting)
        {
            _counting = true;
            Core.Measuring += _ => Measures++;
        }
        OnDrawnViewLoaded();
    }

    private bool _counting;

    /// <summary>Measure passes that started (Chart.Measuring; maps do not raise it), however they were requested.</summary>
    public int Measures { get; private set; }

    public void Unload() => OnDrawnViewUnloaded();

    public void Resize(float width, float height)
    {
        if (width == Width && height == Height) return;
        Width = width;
        Height = height;
        OnDrawnViewSizeChanged();
    }

    /// <summary>
    /// Records a frame into <paramref name="buffer"/> when something is animating or changed; returns false when
    /// the last frame is still valid (nothing to paint).
    /// </summary>
    public bool RenderFrame(CommandBuffer buffer)
    {
        if (CoreCanvas.IsValid) return false;
        var canvas = new SKCanvas(buffer, (int)MathF.Ceiling(Width), (int)MathF.Ceiling(Height));
        CoreCanvas.DrawFrame(new SkiaSharpDrawingContext(CoreCanvas, canvas, ClearColor));
        return true;
    }

    /// <summary>Measures the chart now, synchronously (what the update throttler runs after its delay); for
    /// frame-by-frame rendering on a controlled clock (LvcEngine.HostEngine.SetClock).</summary>
    public void MeasureNow()
    {
        lock (CoreCanvas.Sync) Core.Measure();
    }

    public abstract void PointerMove(float x, float y);

    public abstract void PointerDown(float x, float y, bool secondary);

    public abstract void PointerUp(float x, float y, bool secondary);

    public abstract void PointerLeave();

    /// <summary>A wheel step at (x, y); <paramref name="delta"/> is the browser's deltaY (negative = zoom in).</summary>
    public virtual void Wheel(float x, float y, float delta) { }

    /// <summary>A pinch step around (x, y): <paramref name="scale"/> is the scale since the previous step (above 1 =
    /// the fingers spread).</summary>
    public virtual void Pinch(float x, float y, float scale) { }
}
