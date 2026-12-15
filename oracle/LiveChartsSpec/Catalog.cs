using System.Text.Json.Nodes;
using LiveChartsCore;
using LiveChartsCore.Defaults;
using LiveChartsCore.Drawing;
using LiveChartsCore.Kernel.Sketches;
using LiveChartsCore.Measure;
using LiveChartsCore.SkiaSharpView;
using LiveChartsCore.SkiaSharpView.Drawing.Geometries;
using LiveChartsCore.SkiaSharpView.Drawing.Layouts;
using LiveChartsCore.SkiaSharpView.SKCharts;
using LiveChartsCore.SkiaSharpView.VisualElements;

namespace LiveChartsSpec;

/// <summary>Where a type can appear in a spec.</summary>
public enum Kind { Chart, Series, Axis, PolarAxis, Section, VisualElement, DrawnElement, Paint, PathEffect, Legend, Tooltip, Frame, Shadow, GeoJson, Model }

/// <summary>
/// One spec type: its name, where it goes, the class whose settable properties are its keys (null = no
/// reflected keys), and the keys only the spec has (name -> JSON Schema fragment; "$ref:x" = #/$defs/x).
/// </summary>
public sealed record TypeInfo(string Name, Kind Kind, Type? Clr, Dictionary<string, JsonNode>? Extra = null, string? Doc = null, string[]? Hide = null);

/// <summary>
/// The catalog of every spec type: the single source the JSON Schema (SchemaGen) and the reflection-free
/// accessor table (TableGen, Generated/*.g.cs) are generated from. <see cref="Check"/> verifies it lists exactly
/// what the loader builds.
/// </summary>
[System.Diagnostics.CodeAnalysis.RequiresUnreferencedCode("generator: reflects over the LiveCharts types")]
[System.Diagnostics.CodeAnalysis.RequiresDynamicCode("generator: reflects over the LiveCharts types")]
public static class Catalog
{
    private static JsonNode R(string def) => new JsonObject { ["$ref"] = $"#/$defs/{def}" };
    private static JsonNode S(string json) => JsonNode.Parse(json)!;

    // keys every series accepts beyond its properties (Registry, Data, PointStyles, Ext.*)
    private static readonly string[] Fixed = ["modelType", "geometry", "dataLabel"];

    private static Dictionary<string, JsonNode> SeriesExtra(string[] without, params string[] more)
    {
        var d = SeriesExtra();
        foreach (var k in without.Concat(more)) d.Remove(k);
        return d;
    }

    private static Dictionary<string, JsonNode> SeriesExtra() => new()
    {
        ["values"] = S("""{"type": "array", "items": {"$ref": "#/$defs/dataItem"}}"""),
        ["modelType"] = R("modelType"),
        ["mapping"] = R("mapping"),
        ["key"] = S("""{"type": "string", "description": "field that identifies an item across updates (keyed set reuses items: racing bars)"}"""),
        ["geometry"] = R("seriesGeometry"),
        ["pointStyle"] = R("pointStyle"),
        ["pointAnimation"] = R("pointAnimation"),
        ["visualStates"] = R("visualStates"),
        ["dataLabel"] = R("dataLabel"),
    };

    public static IReadOnlyList<TypeInfo> All { get; } = Build();

    private static List<TypeInfo> Build()
    {
        var list = new List<TypeInfo>
        {
            // charts (the root object, or the items of "charts"): keys are the chart view's properties
            new("cartesian", Kind.Chart, typeof(ICartesianChartView), Doc: "CartesianChart"),
            new("pie", Kind.Chart, typeof(IPieChartView), Doc: "PieChart"),
            new("polar", Kind.Chart, typeof(IPolarChartView), Doc: "PolarChart"),
            new("map", Kind.Chart, typeof(LiveChartsCore.Geo.IGeoMapView), new() { ["center"] = R("point") }, "GeoMap; center = [longitude, latitude]"),
            // (the in-memory chart's Width/Height are the image size, a host concern like "margin")
            new("treemap", Kind.Chart, typeof(SKTreemapChart), Doc: "TreemapChart", Hide: ["Width", "Height"]),
            new("sankey", Kind.Chart, typeof(SKSankeyChart), Doc: "SankeyChart", Hide: ["Width", "Height"]),

            new("axis", Kind.Axis, typeof(Axis)),
            new("dateTimeAxis", Kind.Axis, typeof(DateTimeAxis), new() { ["interval"] = R("timeSpan"), ["dateFormatter"] = R("template") }),
            new("timeSpanAxis", Kind.Axis, typeof(TimeSpanAxis), new() { ["interval"] = R("timeSpan"), ["timeFormatter"] = R("template") }),
            new("logarithmicAxis", Kind.Axis, typeof(LogarithmicAxis), new() { ["logBase"] = S("""{"type": "number"}""") }),
            new("polarAxis", Kind.PolarAxis, typeof(PolarAxis)),
            new("section", Kind.Section, typeof(RectangularSection)),
            new("drawMarginFrame", Kind.Frame, typeof(DrawMarginFrame)),

            new("solid", Kind.Paint, typeof(LiveChartsCore.SkiaSharpView.Painting.SolidColorPaint), new() { ["color"] = R("color") }, Hide: ["Color"]),
            new("linearGradient", Kind.Paint, typeof(LiveChartsCore.SkiaSharpView.Painting.LinearGradientPaint), new()
            {
                ["stops"] = S("""{"type": "array", "items": {"$ref": "#/$defs/color"}}"""), ["start"] = R("point"), ["end"] = R("point"),
                ["positions"] = S("""{"type": "array", "items": {"type": "number"}}"""), ["tileMode"] = S("""{"enum": ["clamp", "repeat", "mirror", "decal"]}"""),
            }),
            new("radialGradient", Kind.Paint, typeof(LiveChartsCore.SkiaSharpView.Painting.RadialGradientPaint), new()
            {
                ["stops"] = S("""{"type": "array", "items": {"$ref": "#/$defs/color"}}"""), ["center"] = R("point"), ["radius"] = S("""{"type": "number"}"""),
                ["positions"] = S("""{"type": "array", "items": {"type": "number"}}"""), ["tileMode"] = S("""{"enum": ["clamp", "repeat", "mirror", "decal"]}"""),
            }),
            new("dash", Kind.PathEffect, null, new() { ["array"] = S("""{"type": "array", "items": {"type": "number"}}"""), ["phase"] = S("""{"type": "number"}""") }),
            new("dropShadow", Kind.Shadow, null, new()
            {
                ["dx"] = S("""{"type": "number"}"""), ["dy"] = S("""{"type": "number"}"""), ["sigmaX"] = S("""{"type": "number"}"""),
                ["sigmaY"] = S("""{"type": "number"}"""), ["color"] = R("color"),
            }),

            // visual elements (chart.visualElements, chart.title)
            new("label", Kind.VisualElement, typeof(LabelGeometry), Doc: "a drawn label visual (XamlDrawnLabelVisual): LabelGeometry keys"),
            new("visual", Kind.VisualElement, null, new()
            {
                ["element"] = R("drawnElement"), ["x"] = S("""{"type": "number"}"""), ["y"] = S("""{"type": "number"}"""),
                ["locationUnit"] = S("""{"enum": ["pixels", "chartValues"]}"""), ["scalesXAt"] = S("""{"type": "integer"}"""),
                ["scalesYAt"] = S("""{"type": "integer"}"""), ["zIndex"] = S("""{"type": "number"}"""),
            }),
            new("geoVisual", Kind.VisualElement, null, new()
            {
                ["longitude"] = S("""{"type": "number"}"""), ["latitude"] = S("""{"type": "number"}"""), ["visual"] = R("visualElement"),
            }),
            new("needle", Kind.VisualElement, typeof(NeedleVisual)),
            new("angularTicks", Kind.VisualElement, typeof(AngularTicksVisual)),

            // drawn elements (inside visuals, tooltip and legend templates)
            new("drawnGeometry", Kind.DrawnElement, typeof(DrawnGeometry), new()
            {
                ["draw"] = R("drawCommands"),
                ["vars"] = S("""{"type": "object", "additionalProperties": {"type": "number"}, "description": "animatable numbers the draw commands read by name; behaviors change them with set"}"""),
            }),
            new("stackLayout", Kind.DrawnElement, typeof(StackLayout), new() { ["children"] = S("""{"type": "array", "items": {"$ref": "#/$defs/drawnElement"}}""") }),
            new("absoluteLayout", Kind.DrawnElement, typeof(AbsoluteLayout), new() { ["children"] = S("""{"type": "array", "items": {"$ref": "#/$defs/drawnElement"}}""") }),
            new("tableLayout", Kind.DrawnElement, typeof(TableLayout), new()
            {
                ["cells"] = S("""
{"type": "array", "items": {"type": "object", "additionalProperties": false, "required": ["row", "column", "content"],
                  "properties": {"row": {"type": "integer"}, "column": {"type": "integer"}, "content": {"$ref": "#/$defs/drawnElement"},
                  "horizontalAlign": {"$ref": "#/$defs/align"}, "verticalAlign": {"$ref": "#/$defs/align"}}}}
"""),
            }),
            new("container", Kind.DrawnElement, typeof(Container), new()
            {
                ["content"] = R("drawnElement"),
                ["geometry"] = S("""{"type": "object", "additionalProperties": false, "properties": {"fill": {"$ref": "#/$defs/paint"}, "stroke": {"$ref": "#/$defs/paint"}}}"""),
            }),
            new("miniature", Kind.DrawnElement, typeof(LiveChartsCore.Drawing.BoundedDrawnGeometry), Doc: "the series miniature (tooltip/legend items)"),

            new("legend", Kind.Legend, null, new() { ["layout"] = R("drawnElement"), ["item"] = R("drawnElement") }, "a legend template"),
            new("heatLegend", Kind.Legend, typeof(SKHeatLegend)),
            new("tooltip", Kind.Tooltip, null, new()
            {
                ["layout"] = R("drawnElement"), ["item"] = R("drawnElement"), ["wedge"] = S("""{"type": "number"}"""),
                ["wedgeThickness"] = S("""{"type": "number"}"""), ["fill"] = R("paint"), ["stroke"] = R("paint"),
                ["easing"] = R("easing"), ["animationsSpeed"] = R("timeSpan"),
            }, "a tooltip template"),

            new("geoJson", Kind.GeoJson, null, new() { ["source"] = S("""{"type": "string"}"""), ["data"] = S("""{"type": "object"}""") }),
        };

        // series: the open generic types of the registry, closed with a number model and the XAML default visual
        foreach (var (name, open) in Registry.SeriesTypes)
            list.Add(new(name, Kind.Series, Close(open, Registry.DefaultVisuals[name]), SeriesExtra()));
        // gauges and sankey are built by Ext factories with fixed model, visual and label types (the XAML classes have no
        // type arguments): no modelType / geometry / dataLabel, and a gauge's values come from gaugeValue
        list.Add(new("gauge", Kind.Series, typeof(PieSeries<ObservableValue>), Merge(SeriesExtra(Fixed, "values"), new() { ["gaugeValue"] = S("""{"type": "number"}""") })));
        list.Add(new("gaugeBackground", Kind.Series, typeof(PieSeries<ObservableValue>), SeriesExtra(Fixed, "values")));
        list.Add(new("angularGauge", Kind.Series, typeof(PieSeries<ObservableValue>), Merge(SeriesExtra(Fixed, "values"), new() { ["gaugeValue"] = S("""{"type": "number"}""") })));
        list.Add(new("sankey", Kind.Series, typeof(SankeySeries<SankeyNode>), Merge(SeriesExtra(Fixed), new()
        {
            ["links"] = S("""
{"type": "array", "items": {"type": "object", "additionalProperties": false, "required": ["source", "target", "weight"],
              "properties": {"source": {"type": "string"}, "target": {"type": "string"}, "weight": {"type": "number"}}}}
"""),
        })));
        list.Add(new("heatLand", Kind.Series, typeof(HeatLandSeries), new()
        {
            ["lands"] = S("""
{"type": "array", "items": {"type": "object", "additionalProperties": false, "required": ["name", "value"],
              "properties": {"name": {"type": "string"}, "value": {"type": "number"}}}}
"""),
        }, Hide: ["Lands"]));

        // drawn geometries by class name (rectangleGeometry, labelGeometry, variableSVGPathGeometry...), found with
        // reflection (the runtime list, Elements.Geometries, is the generated copy of this one)
        foreach (var (name, type) in Reflect.Reflected.Geometries())
            if (!list.Any(t => t.Name == name)) list.Add(new(name, Kind.DrawnElement, type));

        foreach (var (name, type) in Data.Models) list.Add(new(name, Kind.Model, type));
        return list;
    }

    // a series closed with a number model, or the first model its constraints accept (treemap: TreemapNode)
    private static Type Close(Type open, Type visual)
    {
        foreach (var model in new[] { typeof(double) }.Concat(Data.Models.Values))
            try { return open.MakeGenericType(model, visual); } catch (ArgumentException) { }
        throw new InvalidOperationException($"no model satisfies {open.Name}");
    }

    private static Dictionary<string, JsonNode> Merge(Dictionary<string, JsonNode> a, Dictionary<string, JsonNode> b)
    {
        foreach (var (k, v) in b) a[k] = v;
        return a;
    }

    /// <summary>The geometry names a series' "geometry" accepts (Registry.Geometry).</summary>
    public static IEnumerable<string> GeometryNames => Reflect.Reflected.Geometries().Keys.Where(n => n.EndsWith("Geometry")).Select(n => n[..^"Geometry".Length]);

    /// <summary>Every type the loader can build must be in the catalog, and the other way around (a geometry
    /// class missing from the generated table shows here: run 'gentable').</summary>
    public static IEnumerable<string> Check()
    {
        var catalog = All.Where(t => t.Kind is not (Kind.Chart or Kind.Model)).Select(t => t.Name).ToHashSet(StringComparer.OrdinalIgnoreCase);
        var loader = Registry.SeriesTypes.Keys.Concat(Registry.Types.Keys).Concat(Registry.BuiltInTypes).ToHashSet(StringComparer.OrdinalIgnoreCase);
        foreach (var n in loader.Except(catalog)) yield return $"the loader builds '{n}' but the catalog does not list it";
        foreach (var n in catalog.Except(loader).Where(n => n != "miniature")) yield return $"the catalog lists '{n}' but the loader does not build it";
    }
}
