using System.Runtime.CompilerServices;
using LiveChartsCore.SkiaSharpView;

namespace LiveChartsSpec;

/// <summary>
/// "drawMarginFrame": {"type": "drawMarginFrame", "fill": "#32dcdcdc", "stroke": "#64b4b4b4"} - the
/// rectangle behind the plot area (CartesianChart.DrawMarginFrame, XAML {lvc:Frame}).
/// </summary>
internal static class FrameTypes
{
    [ModuleInitializer]
    internal static void Register()
    {
        Registry.Types["drawMarginFrame"] = (v, ctx) =>
        {
            var frame = new DrawMarginFrame();
            Spec.SetProperties(frame, v, ctx);
            return frame;
        };
    }
}
