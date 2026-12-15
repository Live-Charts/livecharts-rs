using System.Text.Json;
using System.Text.Json.Nodes;
using LiveChartsCore.Kernel.Sketches;
using LiveChartsGeneratedCode;
using LiveChartsSpec;

namespace LvcEngine;

/// <summary>
/// One loaded spec: its chart controls (one, or one per chart of a "layout"), the objects it named ("id"), and the
/// spec runtime (update operations and the event channel, SPEC.md 5a/5b).
/// </summary>
public sealed class SpecDocument
{
    private static readonly JsonDocumentOptions s_options = new() { CommentHandling = JsonCommentHandling.Skip, AllowTrailingCommas = true };

    private SpecDocument(int id, List<ChartHost> charts, SpecContext context, Runtime runtime)
    {
        Id = id;
        Charts = charts;
        Context = context;
        Runtime = runtime;
    }

    public int Id { get; }

    public List<ChartHost> Charts { get; }

    public SpecContext Context { get; }

    public Runtime Runtime { get; }

    /// <summary>
    /// Builds the charts of <paramref name="json"/> (as spec/Shim/Parity/Driver.cs builds them, with live controls
    /// instead of the in-memory ones) and loads them. Charts without an "id" get "chart{index}", so every chart is
    /// addressable and emits events. <paramref name="emit"/> receives every event of the channel.
    /// </summary>
    public static SpecDocument Load(int id, string json, bool animations, Action<SpecDocument, JsonObject> emit,
        Action<SourceGenDrawnView>? configure = null, Action<SourceGenDrawnView>? created = null)
    {
        using var doc = JsonDocument.Parse(json, s_options);
        var root = doc.RootElement.Clone();
        var ctx = new SpecContext();
        var charts = new List<ChartHost>();
        try
        {
            var specs = root.TryGetProperty("charts", out var list) ? list.EnumerateArray().ToList() : [root];
            for (var i = 0; i < specs.Count; i++)
            {
                var spec = specs[i];
                SourceGenDrawnView view = (spec.TryGetProperty("chart", out var kind) ? kind.GetString() : "cartesian") switch
                {
                    "cartesian" => new CartesianChart(),
#if !LVC_NO_PIE
                    "pie" => new PieChart(),
#endif
#if !LVC_NO_POLAR
                    "polar" => new PolarChart(),
#endif
#if !LVC_NO_MAP
                    "map" => NewMap(spec),
#endif
#if !LVC_NO_TREEMAP
                    "treemap" => new TreemapChart(),
#endif
#if !LVC_NO_SANKEY
                    "sankey" => new SankeyChart(),
#endif
#if LVC_KINDS
                    var k when LiveChartsSpec.Lite.ChartKinds.Contains(k) => throw LiveChartsSpec.Lite.NotInBuild(k + " chart", k),
#endif
                    var other => throw new SpecException($"unknown chart kind '{other}' (cartesian, pie, polar, map, treemap, sankey)"),
                };
                // the oracle: a hook on the new view, before the spec is applied (a setter can request an update)
                created?.Invoke(view);
                view.AnimationsDisabled = !animations;
                Spec.Apply(spec, view, ctx);
                // the oracle: a hook after the spec is applied and before the view loads (the update throttle)
                configure?.Invoke(view);
                var chartId = spec.TryGetProperty("id", out var cid) ? cid.GetString()! : $"chart{i}";
                ctx.Ids.TryAdd(chartId, view);
                charts.Add(new ChartHost(view, chartId, i));
            }

            if (root.TryGetProperty("sharedAxes", out var shared))
                foreach (var group in shared.EnumerateArray())
                    LiveChartsCore.SharedAxes.Set([.. group.EnumerateArray().Select(a => (ICartesianAxis)ctx.Ids[a.GetString()!])]);

#if !LVC_NO_MAP
            // Runtime emits the core events of the charts in ctx.Ids, and its point lookup needs a series, which a map's
            // hit points (lands) do not have: maps stay out of its view while it subscribes, MapEvents emits theirs
            var maps = charts.Where(c => c.View is GeoMap).ToList();
            foreach (var map in maps) ctx.Ids.Remove(map.SpecId);
#endif
            var runtime = new Runtime(ctx, root);
#if !LVC_NO_MAP
            foreach (var map in maps) ctx.Ids[map.SpecId] = map.View;
#endif

            var document = new SpecDocument(id, charts, ctx, runtime);
            foreach (var chart in charts) chart.Document = document;
            runtime.Emitted += e => emit(document, e);
#if !LVC_NO_MAP
            foreach (var map in maps) MapEvents.Attach(map, e => emit(document, e));
#endif
            foreach (var chart in charts) chart.View.Load();
            return document;
        }
        catch
        {
            foreach (var chart in charts) chart.View.Unload();
            throw;
        }
    }

    /// <summary>The path of the world map file a NoWorldMap build reads (the page provides it, see lvc-engine.js worldMap).</summary>
    public const string WorldMapFile = "lvc:world.geojson";

    /// <summary>
    /// A map control. A build with <c>-p:NoWorldMap=true</c> leaves LiveChartsCore's embedded world map out of the wasm
    /// (an ILC substitution: the resource is removed and Maps.GetWorldMap returns null), so the control starts without
    /// a map and gets the world map from the page's file <see cref="WorldMapFile"/>; a spec's own "activeMap" replaces it.
    /// </summary>
#if !LVC_NO_MAP
    private static GeoMap NewMap(JsonElement spec)
    {
        var map = new GeoMap();
        if (map.ActiveMap is null && !spec.TryGetProperty("activeMap", out _))
        {
            using var stream = HostEngine.TryOpenFile(WorldMapFile) ?? throw new SpecException(
                "this engine build has no built-in world map (NoWorldMap): give the page's world map, " +
                "LiveChartsEngine.worldMap = <GeoJSON text> or load(spec, { worldMap })");
            using var reader = new StreamReader(stream);
            map.ActiveMap = LiveChartsCore.Geo.Maps.GetMapFromStreamReader(reader);
        }
        return map;
    }
#endif

    /// <summary>Applies update operations (one or an array); returns the last operation's result.</summary>
    public JsonNode? Apply(string json)
    {
        using var doc = JsonDocument.Parse(json, s_options);
        return Runtime.Apply(doc.RootElement);
    }

    public void Unload()
    {
        foreach (var chart in Charts) chart.View.Unload();
    }
}

/// <summary>A chart of a document, as the page addresses it (a handle), with the pointer state of its events.</summary>
public sealed class ChartHost(SourceGenDrawnView view, string specId, int index)
{
    public SourceGenDrawnView View { get; } = view;

    /// <summary>The chart's "id" in the spec (or "chart{index}").</summary>
    public string SpecId { get; } = specId;

    /// <summary>Position in the spec's "charts" (0 for a single chart).</summary>
    public int Index { get; } = index;

    public SpecDocument Document { get; set; } = null!;

    /// <summary>A button is down (the "pressed" field of pointer events).</summary>
    public bool Pressed { get; set; }
}
