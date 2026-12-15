using System.Runtime.CompilerServices;
using System.Text;
using System.Text.Json;
using LiveChartsCore.Geo;
using LiveChartsCore.SkiaSharpView;

namespace LiveChartsSpec;

#if !LVC_NO_MAP // the map types are left out of builds without maps (-p:LvcKinds, SIZE-LITE.md)
/// <summary>
/// Maps ({"chart": "map"}, a GeoMap; its keys are GeoMap properties: mapProjection, minLatitude..., legend, title).
///   {"type": "heatLand", "name": "...", "lands": [{"name": "bra", "value": 13}], "heatMap": ["#..."], "colorStops": [...]}
///       HeatLandSeries; a land's name is the map feature's shortName.
///   "activeMap": {"type": "geoJson", "source": "assets/mexico-states.geojson"}   a GeoJSON map (DrawnMap) from a
///       resource path, relative to the spec (the host resolves it: file, URL...), or inline: {"type": "geoJson", "data": {...}}.
///       Without activeMap the map is the built-in world map.
/// "center": [-95, 35] (maps): where the globe looks, the end state of the rotateTo command.
/// Markers: "visualElements": [{"type": "geoVisual", "longitude": .., "latitude": .., "visual": {...}}] (Ext.Visuals.cs).
/// </summary>
internal static class MapTypes
{
    private static readonly HashSet<string> s_mapKeys = ["source", "data"];

    [ModuleInitializer]
    internal static void Register()
    {
        Registry.Types["heatLand"] = (v, ctx) =>
        {
            var series = new HeatLandSeries();
            Registry.ApplyTypeDefaults(series, "heatLand", ctx);
            Spec.SetProperties(series, v, ctx);
            return series;
        };
        // "center": [longitude, latitude] on a map: where the globe looks (the end state of the rotateTo command)
        Spec.ChartKeys["center"] = (chart, v, ctx) =>
        {
            var core = (chart as LiveChartsCore.Kernel.Sketches.IChartView)?.CoreChart as LiveChartsCore.GeoMapChart
                ?? throw new SpecException("\"center\" is a map key");
            core.CenterLongitude = v[0].GetDouble();
            core.CenterLatitude = v[1].GetDouble();
        };
        Registry.Types["geoJson"] = (v, ctx) =>
        {
            foreach (var p in v.EnumerateObject())
                if (p.Name is not ("type" or "id" or "$comment") && !s_mapKeys.Contains(p.Name)) throw new SpecException($"geoJson: unknown key '{p.Name}'");
            using var reader = v.TryGetProperty("data", out var data)
                ? new StreamReader(new MemoryStream(Encoding.UTF8.GetBytes(data.GetRawText())))
                : new StreamReader(SpecResources.Open(v.GetProperty("source").GetString()!));
            return Maps.GetMapFromStreamReader(reader);
        };
    }
}
#endif

/// <summary>Resources a spec refers to by path (GeoJSON maps...): relative paths resolve against the spec's folder.</summary>
public static class SpecResources
{
    /// <summary>The folder of the spec being loaded (set by the host).</summary>
    public static string? BaseDirectory { get; set; }

    /// <summary>The host's resolver; the default opens files relative to <see cref="BaseDirectory"/>.</summary>
    public static Func<string, Stream> Open { get; set; } = path =>
        File.OpenRead(Path.IsPathRooted(path) || BaseDirectory is null ? path : Path.Combine(BaseDirectory, path));
}
