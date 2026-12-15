using LiveChartsCore;
using LiveChartsCore.Drawing;
using LiveChartsCore.Kernel.Sketches;
using LiveChartsCore.Measure;
using LiveChartsCore.SkiaSharpView;
using SkiaSharp;

namespace LiveChartsGeneratedCode;

/// <summary>The platform half of the cartesian, pie, polar, treemap and sankey controls (see SourceGenDrawnView).</summary>
public abstract partial class SourceGenChart : SourceGenDrawnView, IChartView
{
    protected SourceGenChart()
    {
        InitializeChartControl();
        InitializeObservedProperties();
    }

    protected override Chart Core => CoreChart;

    LvcColor IChartView.BackColor => Background != SKColors.Empty ? Background.AsLvcColor() : CoreCanvas._virtualBackgroundColor;

    protected override void OnDrawnViewSizeChanged() => CoreChart?.Update();

    protected override void OnDrawnViewLoaded()
    {
        StartObserving();
        CoreChart.Load();
    }

    protected override void OnDrawnViewUnloaded()
    {
        StopObserving();
        CoreChart.Unload();
    }

    public override void PointerMove(float x, float y) => CoreChart.InvokePointerMove(new LvcPoint(x, y));

    public override void PointerDown(float x, float y, bool secondary) => CoreChart.InvokePointerDown(new LvcPoint(x, y), secondary);

    public override void PointerUp(float x, float y, bool secondary) => CoreChart.InvokePointerUp(new LvcPoint(x, y), secondary);

    public override void PointerLeave() => CoreChart.InvokePointerLeft();
}

public partial class SourceGenCartesianChart
{
    /// <summary>Zoom at the pointer, as the desktop views do (only when the zoom mode zooms).</summary>
    public override void Wheel(float x, float y, float delta)
    {
        if ((ZoomMode & (ZoomAndPanMode.ZoomX | ZoomAndPanMode.ZoomY)) == 0) return;
        ((CartesianChartEngine)CoreChart).Zoom(ZoomMode, new LvcPoint(x, y), delta < 0 ? ZoomDirection.ZoomIn : ZoomDirection.ZoomOut);
    }

    /// <summary>A pinch, as the MAUI and WinUI views forward it (the pivot in pixels, the gesture's scale).</summary>
    public override void Pinch(float x, float y, float scale) =>
        ((CartesianChartEngine)CoreChart).Zoom(ZoomMode, new LvcPoint(x, y), ZoomDirection.DefinedByScaleFactor, scale);
}

#if !LVC_NO_PIE
public partial class SourceGenPieChart { }
#endif
#if !LVC_NO_POLAR
public partial class SourceGenPolarChart { }
#endif
#if !LVC_NO_TREEMAP
public partial class SourceGenTreemapChart { }
#endif
#if !LVC_NO_SANKEY
public partial class SourceGenSankeyChart { }
#endif
