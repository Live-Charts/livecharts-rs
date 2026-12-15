#if !LVC_NO_PIE
// left out of builds without this chart kind (-p:LvcKinds, SIZE-LITE.md)
using System.Collections.ObjectModel;
using System.Runtime.CompilerServices;
using System.Text.Json;
using LiveChartsCore;
using LiveChartsCore.Defaults;
using LiveChartsCore.Kernel.Sketches;
using LiveChartsCore.SkiaSharpView;
using LiveChartsCore.SkiaSharpView.VisualElements;
#if LVC_LITE
// the lite profile (Ext.Lite.cs): gauges are the pie series' one closed type
using GaugeSeries = LiveChartsCore.SkiaSharpView.PieSeries<object, LiveChartsCore.SkiaSharpView.Drawing.Geometries.DoughnutGeometry, LiveChartsSpec.DrawnLabelGeometry>;
#else
using GaugeSeries = LiveChartsCore.SkiaSharpView.PieSeries<LiveChartsCore.Defaults.ObservableValue>;
#endif

namespace LiveChartsSpec;

/// <summary>
/// Gauges, as the XAML gauge classes build them (XamlGaugeSeries, XamlGaugeBackgroundSeries,
/// XamlAngularGaugeSeries, XamlNeedle, XamlAngularTicks); every other key is a PieSeries / visual property.
///   {"type": "gauge", "gaugeValue": 30, ...}   one ring of a solid gauge: a gauge PieSeries whose values put
///                                              gaugeValue in its own slot (its position among the chart's
///                                              non-fill pie series) and null in the others
///   {"type": "gaugeBackground", ...}           the track behind the rings: a gauge-fill PieSeries (zIndex -1,
///                                              not in the legend) with a 0 for every ring
///   {"type": "angularGauge", "gaugeValue": 60} one section of an angular gauge (values [gaugeValue], not
///                                              hoverable, no labels, relative to the chart's minValue)
///   {"type": "needle", "value": 45}            NeedleVisual (visualElements)
///   {"type": "angularTicks", ...}              AngularTicksVisual (visualElements)
/// The public C# equivalent is GaugeGenerator.BuildSolidGauge / BuildAngularGaugeSections (GaugeItem).
/// </summary>
internal static class GaugeTypes
{
    private static readonly ConditionalWeakTable<ISeries, ObservableValue> s_rings = new();
    private static readonly ConditionalWeakTable<ISeries, object> s_backgrounds = new();
    private static readonly ConditionalWeakTable<ISeries, ObservableValue> s_angular = new();

    /// <summary>
    /// "gaugeValue" is live: {"op": "set", "target": "south", "path": "gaugeValue", "value": 70} changes the ring's
    /// (or angular section's) value in place, so it animates, without the host knowing the ring's slot.
    /// </summary>
    public static bool TrySetGaugeValue(object series, double value)
    {
        if (series is not ISeries s) return false;
        if (s_rings.TryGetValue(s, out var ring)) { ring.Value = value; return true; }
        if (s_angular.TryGetValue(s, out var section)) { section.Value = value; return true; }
        return false;
    }
    private static readonly HashSet<string> s_skip = ["gaugeValue", "values"];

    [ModuleInitializer]
    internal static void Register()
    {
        Registry.Types["gauge"] = (v, ctx) =>
        {
            var s = new GaugeSeries(isGauge: true);
            s_rings.AddOrUpdate(s, new ObservableValue(GaugeValue(v)));
            return Configure(s, "gauge", v, ctx);
        };
        Registry.Types["gaugeBackground"] = (v, ctx) =>
        {
            var s = new GaugeSeries(isGauge: true, isGaugeFill: true)
            {
                ZIndex = -1,
                IsFillSeries = true,
                IsVisibleAtLegend = false,
                Values = new ObservableCollection<ObservableValue>([new(0)])
            };
            s_backgrounds.AddOrUpdate(s, s);
            return Configure(s, "gaugeBackground", v, ctx);
        };
        Registry.Types["angularGauge"] = (v, ctx) =>
        {
            var section = new ObservableValue(GaugeValue(v));
            var s = new GaugeSeries(isGauge: true)
            {
                Values = new ObservableCollection<ObservableValue>([section]),
                HoverPushout = 0,
                IsHoverable = false,
                DataLabelsPaint = null,
                AnimationsSpeed = TimeSpan.Zero,
                IsRelativeToMinValue = true
            };
            s_angular.AddOrUpdate(s, section);
            return Configure(s, "angularGauge", v, ctx);
        };
        Registry.Types["needle"] = (v, ctx) => Visual(new NeedleVisual(), "needle", v, ctx);
        Registry.Types["angularTicks"] = (v, ctx) => Visual(new AngularTicksVisual(), "angularTicks", v, ctx);

        Spec.AfterApply.Add(AssignSlots);
    }

    private static double GaugeValue(JsonElement v) => v.TryGetProperty("gaugeValue", out var g) ? g.GetDouble() : 0;

    private static object Configure(ISeries series, string name, JsonElement v, SpecContext ctx)
    {
        // a gauge's values come from gaugeValue / the chart's rings, its visual and label types are fixed
        // (XamlGaugeSeries has no type arguments): these keys would be ignored, so they are errors
        foreach (var key in s_fixed)
            if (v.TryGetProperty(key, out _)) throw new SpecException($"'{name}' does not take \"{key}\" (gauge series are PieSeries<ObservableValue> built from gaugeValue)");
        var skip = new HashSet<string>(s_skip.Concat(Registry.SeriesKeyNames).Where(k => k != "dataLabel"), StringComparer.OrdinalIgnoreCase);
        if (ctx.Defaults.TryGetValue("series", out var all)) Spec.SetProperties(series, all, ctx, skip);
        if (ctx.Defaults.TryGetValue(name, out var d)) Spec.SetProperties(series, d, ctx, skip);
        Spec.SetProperties(series, v, ctx, skip);
        Registry.ApplySeriesKeys(series, typeof(ObservableValue), v, ctx); // mapping, pointStyle, visualStates, pointAnimation
        return series;
    }

    private static readonly string[] s_fixed = ["values", "geometry", "dataLabel"];

    private static object Visual(object visual, string name, JsonElement v, SpecContext ctx)
    {
        if (ctx.Defaults.TryGetValue(name, out var d)) Spec.SetProperties(visual, d, ctx);
        Spec.SetProperties(visual, v, ctx);
        return visual;
    }

    // what XamlGeneration.SetupGaugeSeries / SetupBackgroundGaugeSeries compute on every measure
    private static void AssignSlots(object chartView, SpecContext ctx)
    {
        if (chartView is not IPieChartView pie || pie.Series is null) return;
        var rings = pie.Series.Where(x => x is IPieSeries p && !p.IsFillSeries).ToArray();

        for (var i = 0; i < rings.Length; i++)
        {
            if (!s_rings.TryGetValue(rings[i], out var value)) continue;
            var values = new ObservableCollection<ObservableValue?>();
            for (var j = 0; j < rings.Length; j++) values.Add(j == i ? value : null);
#if LVC_LITE
            ((ISeries)rings[i]).Values = values;
#else
            ((GaugeSeries)rings[i]).Values = values!;
#endif
        }

        foreach (var s in pie.Series)
        {
            if (!s_backgrounds.TryGetValue(s, out _)) continue;
            ((GaugeSeries)s).Values = new ObservableCollection<ObservableValue>(rings.Select(_ => new ObservableValue(0)));
        }
    }
}
#endif
