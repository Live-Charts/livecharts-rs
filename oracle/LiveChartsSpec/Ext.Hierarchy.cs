using System.Collections;
using System.Runtime.CompilerServices;
using System.Text.Json;
using LiveChartsCore.Defaults;
using LiveChartsCore.SkiaSharpView;
using LiveChartsCore.SkiaSharpView.Drawing.Geometries;
using LiveChartsCore.SkiaSharpView.SKCharts;

namespace LiveChartsSpec;

/// <summary>
/// Hierarchical and flow data, and the heat legend:
///   treemap: "modelType": "treemapNode", values [{"name": "Asia", "children": [{"value": 1400, "name": "China"}]}]
///            (TreemapNode; an inner node's value 0 = the sum of its leaves)
///   {"type": "sankey", "values": [{"name": "Bills"}, ...], "links": [{"source": "Bills", "target": "Savings", "weight": 80}]}
///            SankeySeries&lt;SankeyNode&gt; (XamlSankeySeries); a link's source/target name a node by its "id" when the
///            node has one, else by its "name" (C# links hold the node objects themselves)
///   {"type": "heatLegend", "badgePadding": [30, 20, 8, 20]}   SKHeatLegend, for a chart's "legend"
/// </summary>
internal static class HierarchyTypes
{
    private static readonly HashSet<string> s_sankeyKeys = ["values", "links"];

    [ModuleInitializer]
    internal static void Register()
    {
#if !LVC_NO_TREEMAP
        Data.Models["treemapNode"] = typeof(TreemapNode);
#endif
#if !LVC_NO_SANKEY
        Data.Models["sankeyNode"] = typeof(SankeyNode);

        Registry.Types["sankey"] = (v, ctx) =>
        {
            var series = new SankeySeries<SankeyNode, ColoredRoundedRectangleGeometry, LabelGeometry>();
            // the visual and label types are fixed (XamlSankeySeries): these keys would be ignored, so they are errors
            foreach (var key in new[] { "geometry", "dataLabel" })
                if (v.TryGetProperty(key, out _)) throw new SpecException($"'sankey' does not take \"{key}\" (SankeySeries<SankeyNode, ColoredRoundedRectangleGeometry>)");
            Registry.ApplyTypeDefaults(series, "sankey", ctx);
            Spec.SetProperties(series, v, ctx, new HashSet<string>(s_sankeyKeys.Concat(Registry.SeriesKeyNames).Where(k => k != "dataLabel"), StringComparer.OrdinalIgnoreCase));

            var nodes = new List<SankeyNode>();
            var byKey = new Dictionary<string, SankeyNode>();
            if (v.TryGetProperty("values", out var values))
                foreach (var n in values.EnumerateArray())
                {
                    var node = new SankeyNode();
                    Spec.SetProperties(node, n, ctx); // "id" is a meta key, skipped
                    var key = n.TryGetProperty("id", out var id) ? id.GetString()! : node.Name ?? "";
                    if (!byKey.TryAdd(key, node)) throw new SpecException($"sankey: two nodes are named '{key}', give them an \"id\"");
                    nodes.Add(node);
                }
            series.Values = nodes;

            if (v.TryGetProperty("links", out var links))
            {
                SankeyNode Node(JsonElement l, string end) =>
                    byKey.TryGetValue(l.GetProperty(end).GetString()!, out var n) ? n : throw new SpecException($"sankey: no node '{l.GetProperty(end).GetString()}' ({end})");
                series.Links = [.. links.EnumerateArray().Select(l => new SankeyLink<SankeyNode>(Node(l, "source"), Node(l, "target"), l.GetProperty("weight").GetDouble()))];
            }
            Registry.ApplySeriesKeys(series, typeof(SankeyNode), v, ctx); // mapping, pointStyle, visualStates, pointAnimation
            return series;
        };
#endif

        Registry.Types["heatLegend"] = (v, ctx) =>
        {
            var legend = new SKHeatLegend();
            Registry.ApplyTypeDefaults(legend, "heatLegend", ctx);
            Spec.SetProperties(legend, v, ctx);
            return legend;
        };
    }
}
