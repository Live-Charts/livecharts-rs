#if !LVC_NO_MAP
// left out of builds without this chart kind (-p:LvcKinds, SIZE-LITE.md)
using LiveChartsCore;
using LiveChartsCore.Drawing;
using LiveChartsCore.Geo;
using LiveChartsCore.Measure;
using SkiaSharp;

namespace LiveChartsGeneratedCode;

/// <summary>The platform half of the map control (GeoMapChart has its own pointer handling: pan, wheel zoom).</summary>
public abstract partial class SourceGenMapChart : SourceGenDrawnView, IGeoMapView
{
    protected SourceGenMapChart()
    {
        try { InitializeChartControl(); }
        catch (Exception) when (!HasBuiltInWorldMap)
        {
            // a -p:NoWorldMap=true build (PLAN-2-3.md, "Size"): the shared InitializeChartControl ends with
            // ActiveMap = Maps.GetWorldMap(), which throws without the embedded resource; finish it here (its last two
            // lines) and leave ActiveMap null: SpecDocument.NewMap gives the map the page's world map file
            SyncContext = new object();
            Tooltip = new LiveChartsCore.SkiaSharpView.SKCharts.SKDefaultGeoTooltip();
        }
    }

    /// <summary>Whether LiveChartsCore's world map is in this build (-p:NoWorldMap=true removes it).</summary>
    public static bool HasBuiltInWorldMap { get; } =
        typeof(Maps).Assembly.GetManifestResourceInfo("LiveChartsCore.Geo.world.geojson") is not null;

    protected override Chart Core => CoreChart;

    /// <summary>Maps clear with their background as set (transparent by default), as SKGeoMap does.</summary>
    protected override SKColor ClearColor => Background;

    protected override void OnDrawnViewSizeChanged() => CoreChart?.Update();

    protected override void OnDrawnViewLoaded() => CoreChart?.Load();

    protected override void OnDrawnViewUnloaded() => CoreChart?.Unload();

    public override void PointerMove(float x, float y) => CoreChart.InvokePointerMove(new LvcPoint(x, y));

    public override void PointerDown(float x, float y, bool secondary) => CoreChart.InvokePointerDown(new LvcPoint(x, y), secondary);

    public override void PointerUp(float x, float y, bool secondary) => CoreChart.InvokePointerUp(new LvcPoint(x, y), secondary);

    public override void PointerLeave() => CoreChart.InvokePointerLeft();

    public override void Wheel(float x, float y, float delta) =>
        CoreChart.InvokePointerWheel(new LvcPoint(x, y), delta < 0 ? ZoomDirection.ZoomIn : ZoomDirection.ZoomOut);
}
#endif
