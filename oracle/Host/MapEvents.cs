#if !LVC_NO_MAP
// left out of builds without this chart kind (-p:LvcKinds, SIZE-LITE.md)
using System.Text.Json.Nodes;
using LiveChartsCore.Drawing;
using LiveChartsCore.Geo;
using LiveChartsCore.Kernel;

namespace LvcEngine;

/// <summary>
/// The event channel (SPEC.md 5b) for maps. Runtime (spec/LiveChartsSpec) describes a point by its series, and a
/// map's points are lands without one, so the engine emits a map's events itself, in the same shape: a point is
/// {"series": null, "land": short name, "landName", "index"}.
/// </summary>
public static class MapEvents
{
    /// <summary>Subscribes to the map's core events (Runtime does the same for the other charts).</summary>
    public static void Attach(ChartHost map, Action<JsonObject> emit)
    {
        var view = (GeoMap)map.View;
        view.DataPointerDown += (_, points) => emit(Event("dataPointerDown", map, new() { ["points"] = Points(points) }));
        view.HoveredPointsChanged += (_, n, o) => emit(Event("hoveredPointsChanged", map, new() { ["points"] = Points(n), ["previous"] = Points(o) }));
        view.UpdateStarted += _ => emit(Event("updateStarted", map, []));
    }

    /// <summary>pointerDown / pointerMove / pointerUp with the land under the pointer.</summary>
    public static void Pointer(ChartHost map, string kind, float x, float y, Action<JsonObject> emit) =>
        emit(Event("pointer" + char.ToUpperInvariant(kind[0]) + kind[1..], map, new()
        {
            ["pointer"] = new JsonArray(x, y),
            ["pressed"] = map.Pressed,
            ["points"] = Points(((GeoMap)map.View).GetPointsAt(new LvcPointD(x, y))),
        }));

    private static JsonObject Event(string name, ChartHost map, JsonObject payload)
    {
        var e = new JsonObject { ["event"] = name, ["chart"] = map.SpecId };
        foreach (var (k, v) in payload.ToList()) { payload.Remove(k); e[k] = v; }
        return e;
    }

    private static JsonArray Points(IEnumerable<ChartPoint>? points)
    {
        var a = new JsonArray();
        foreach (var p in points ?? [])
            a.Add((JsonNode)new JsonObject
            {
                ["series"] = null,
                ["land"] = (p.Context.DataSource as LandDefinition)?.ShortName,
                ["landName"] = (p.Context.DataSource as LandDefinition)?.Name,
                ["index"] = p.Index,
            });
        return a;
    }
}
#endif
