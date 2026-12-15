using System.Globalization;
using System.Text.Json;
using LiveChartsCore;
using LiveChartsCore.Defaults;
using LiveChartsCore.Drawing;
using LiveChartsCore.Measure;
using LiveChartsCore.Painting;
using LiveChartsCore.SkiaSharpView;
using LiveChartsCore.SkiaSharpView.Drawing.Geometries;
using LiveChartsCore.SkiaSharpView.Painting;
using LiveChartsCore.SkiaSharpView.Painting.Effects;
using LiveChartsCore.SkiaSharpView.VisualElements;
using SkiaSharp;

namespace LiveChartsSpec;

/// <summary>
/// The backend-specific half of the spec: which class each "type" name builds, and how values that
/// are not plain JSON (colors, paints, paddings, points) are read. Names follow the XAML classes
/// (XamlColumnSeries -> "column", with the same default visual).
/// </summary>
public static class Registry
{
    // open generic series types by spec name; the model type comes from the data, the visual from "geometry"
    private static readonly Dictionary<string, Type> s_series = new(StringComparer.OrdinalIgnoreCase)
    {
        ["line"] = typeof(LineSeries<,>),
        ["column"] = typeof(ColumnSeries<,>),
        ["row"] = typeof(RowSeries<,>),
        ["rangeColumn"] = typeof(RangeColumnSeries<,>),
        ["rangeRow"] = typeof(RangeRowSeries<,>),
        ["rangeLine"] = typeof(RangeLineSeries<,>),
        ["stepLine"] = typeof(StepLineSeries<,>),
        ["scatter"] = typeof(ScatterSeries<,>),
        ["candlesticks"] = typeof(CandlesticksSeries<,>),
        ["ohlc"] = typeof(OhlcSeries<,>),
        ["box"] = typeof(BoxSeries<,>),
        ["heat"] = typeof(HeatSeries<,>),
        ["pie"] = typeof(PieSeries<,>),
        ["treemap"] = typeof(TreemapSeries<,>),
        ["polarLine"] = typeof(PolarLineSeries<,>),
        ["stackedArea"] = typeof(StackedAreaSeries<,>),
        ["stackedStepArea"] = typeof(StackedStepAreaSeries<,>),
        ["stackedColumn"] = typeof(StackedColumnSeries<,>),
        ["stackedRow"] = typeof(StackedRowSeries<,>),
    };

    // the visual each XAML series class uses by default (Series.cs [XamlClass(..., TVisual = ...)])
    private static readonly Dictionary<string, Type> s_defaultVisual = new(StringComparer.OrdinalIgnoreCase)
    {
        ["line"] = typeof(CircleGeometry), ["rangeLine"] = typeof(CircleGeometry), ["stepLine"] = typeof(CircleGeometry),
        ["scatter"] = typeof(CircleGeometry), ["polarLine"] = typeof(CircleGeometry), ["stackedArea"] = typeof(CircleGeometry),
        ["stackedStepArea"] = typeof(CircleGeometry),
        ["column"] = typeof(RoundedRectangleGeometry), ["row"] = typeof(RoundedRectangleGeometry),
        ["rangeColumn"] = typeof(RoundedRectangleGeometry), ["rangeRow"] = typeof(RoundedRectangleGeometry),
        ["stackedColumn"] = typeof(RoundedRectangleGeometry), ["stackedRow"] = typeof(RoundedRectangleGeometry),
        ["treemap"] = typeof(RoundedRectangleGeometry),
        ["candlesticks"] = typeof(CandlestickGeometry), ["ohlc"] = typeof(OhlcGeometry), ["box"] = typeof(BoxGeometry),
        ["heat"] = typeof(ColoredRectangleGeometry), ["pie"] = typeof(DoughnutGeometry),
    };

    /// <summary>
    /// Extension types: name -> factory(json, ctx) returning the configured object. Ext.*.cs files
    /// register here from a [ModuleInitializer], so new types never need edits to this file.
    /// A factory usually creates the object then calls Spec.SetProperties(obj, json, ctx, skip).
    /// </summary>
    public static Dictionary<string, Func<JsonElement, SpecContext, object>> Types { get; } = new(StringComparer.OrdinalIgnoreCase);

    /// <summary>For the catalog: series names -> open generic types, their XAML default visuals, and the
    /// types the switch in <see cref="Create"/> builds.</summary>
    public static IReadOnlyDictionary<string, Type> SeriesTypes => s_series;
    public static IReadOnlyDictionary<string, Type> DefaultVisuals => s_defaultVisual;
    public static readonly string[] BuiltInTypes = ["axis", "polarAxis", "section", "label", "solid", "linearGradient", "radialGradient", "dash"];

    /// <summary>A geometry class by spec name ("star" = StarGeometry), exact class-name casing as before.</summary>
    public static Type Geometry(string name) =>
        Reflect.GeometryByClassName($"{char.ToUpperInvariant(name[0])}{name[1..]}Geometry")
        ?? throw new SpecException($"unknown geometry '{name}'");

    /// <summary>Builds the object a {"type": ...} JSON object describes.</summary>
    public static object Create(JsonElement v, Type expected, SpecContext ctx)
    {
        var name = v.GetProperty("type").GetString()!;
        object result;
#if LVC_KINDS
        Lite.CheckKind(name); // a type of a chart kind this build leaves out (-p:LvcKinds)
#endif

        if (s_series.TryGetValue(name, out var open))
        {
#if LVC_LITE
            result = CreateLite(name, open, v, ctx);
#else
            var model = Data.ModelType(v);
            var (visual, geometrySvg) = v.TryGetProperty("geometry", out var g) ? Geometries.Resolve(g) : (s_defaultVisual[name], null);
            // "dataLabel" (Ext.Labels.cs) picks the label type: the 3-argument generic (TModel, TVisual, TLabel);
            // the closed type comes from the generated table (Reflect), no MakeGenericType
            result = Reflect.CreateSeries(open, model, visual, LabelType(v));
            ApplyDefaults(result, name, ctx);
            Spec.SetProperties(result, v, ctx, SeriesKeys.Count == 0 ? s_seriesSpecial : new HashSet<string>(s_seriesSpecial.Concat(SeriesKeys.Keys)));
            if (geometrySvg is not null) ((ISeries)result).GeometrySvg = geometrySvg; // procedural geometries (Ext.Geometries.cs)
            if (v.TryGetProperty("mapping", out var mapping))
                Reflect.SetMapping(result, model, mapping);
            else if (model == typeof(SpecModel))
                ((ISeries<SpecModel>)result).Mapping = Mappings.Build<SpecModel>(DefaultMapping);
            if (v.TryGetProperty("values", out var values))
                ((ISeries)result).Values = Data.Values(values, model, ctx);
            if (model == typeof(SpecModel)) SpecModel.BindAll(result);
            AttachSeriesKeys((ISeries)result, v, ctx);
#endif
        }
        else if (Types.TryGetValue(name, out var factory))
        {
            // extension types (Ext.*.cs): the factory builds and fully configures the object
            result = factory(v, ctx);
        }
        else
        {
            LabelGeometry? label = null;
            result = name switch
            {
                "axis" => new Axis(),
                "polarAxis" => new PolarAxis(),
                "section" => new RectangularSection(),
                "label" => new DrawnLabelVisual(label = new LabelGeometry { HorizontalAlign = Align.Start, VerticalAlign = Align.Start }),
                "solid" or "linearGradient" or "radialGradient" => Paint(v, ctx),
                "dash" => new DashEffect(Floats(v.GetProperty("array")), v.TryGetProperty("phase", out var ph) ? ph.GetSingle() : 0),
                _ => throw new SpecException($"unknown type '{name}'")
            };

            // a drawn label exposes the LabelGeometry properties, as XamlDrawnLabelVisual does
            var target = (object?)label ?? result;
            if (result is not LiveChartsCore.Painting.Paint and not DashEffect)
            {
                ApplyDefaults(target, name, ctx);
                Spec.SetProperties(target, v, ctx);
                // a paint set on the label goes through the visual's Paint, as DrawnLabelVisual(LabelGeometry) does;
                // otherwise the theme takes the label's paint for unset and replaces it on measure
                if (result is DrawnLabelVisual drawn && label!.Paint is { } labelPaint) drawn.Paint = labelPaint;
            }
        }

        if (v.TryGetProperty("id", out var id)) ctx.Ids[id.GetString()!] = result;
        if (!expected.IsInstanceOfType(result)) throw new SpecException($"'{name}' is not a {expected.Name}");
        return result;
    }

#if LVC_LITE
    /// <summary>
    /// A series in the lite profile (Ext.Lite.cs, SIZE-LITE.md): one closed type per series kind, XSeries&lt;object, visual,
    /// DrawnLabelGeometry&gt;; the values collection and the mapping are what the full build gives a series of that model.
    /// </summary>
    private static object CreateLite(string name, Type open, JsonElement v, SpecContext ctx)
    {
        var model = Data.ModelType(v);
        var visual = Lite.Visual(name);
        string? shape = null;
        if (v.TryGetProperty("geometry", out var g))
        {
            var (chosen, program) = Geometries.Resolve(g);
            if (visual == typeof(ShapeGeometry))
                shape = program ?? (typeof(IVariableSvgPath).IsAssignableFrom(chosen) ? null : Lite.ShapeOf(chosen));
            else if (chosen != visual)
                throw new SpecException($"this build's table is the '{Reflect.Table.Profile}' profile: '{name}' draws its points with {visual.Name} only (\"geometry\" is not in this build)");
        }
        else if (visual == typeof(ShapeGeometry)) shape = Lite.ShapeOf(s_defaultVisual[name]);

        var result = Reflect.CreateSeries(open, typeof(object), visual, typeof(DrawnLabelGeometry));
        var boxed = Lite.BoxesNumbers(model, v);
        Lite.SetModel(result, boxed ? typeof(object) : model);
        // TreemapSeries<TreemapNode> wires these in its constructor (TModel == TreemapNode); a TreemapSeries<object> does not
        if (result is TreemapSeries<object, RoundedRectangleGeometry, DrawnLabelGeometry> treemap && model == typeof(TreemapNode))
        {
            treemap.ValueMapper = m => ((TreemapNode)m).Value;
            treemap.ChildrenMapper = m => ((TreemapNode)m).Children;
            treemap.LabelMapper = m => ((TreemapNode)m).Name;
        }
        ApplyDefaults(result, name, ctx);
        Spec.SetProperties(result, v, ctx, SeriesKeys.Count == 0 ? s_seriesSpecial : new HashSet<string>(s_seriesSpecial.Concat(SeriesKeys.Keys)));
        var series = (ISeries)result;
        // the shape: a draw program replaces any geometrySvg (as the full build sets it last); a named geometry only
        // fills an unset one ("geometrySvg" with "variableSVGPath" is the path itself)
        if (shape is not null && (shape[0] == '[' || series.GeometrySvg is null)) series.GeometrySvg = shape;
        var lite = (ISeries<object>)result;
        if (v.TryGetProperty("mapping", out var mapping)) lite.Mapping = Mappings.Build<object>(mapping);
        else if (model == typeof(SpecModel)) lite.Mapping = Mappings.Build<object>(DefaultMapping);
        if (v.TryGetProperty("values", out var values))
            series.Values = Data.Values(values, boxed ? typeof(object) : model, ctx);
        if (model == typeof(SpecModel)) SpecModel.BindAll(result);
        AttachSeriesKeys(series, v, ctx);
        return result;
    }
#endif

    /// <summary>The data model of a series (the type its values hold), for the update runtime.</summary>
    public static Type? ModelOf(object series) =>
#if LVC_LITE
        Lite.ModelOf(series) ??
#endif
        Reflect.SeriesModel(series.GetType());

    /// <summary>The series label type for a series spec (null = the default LabelGeometry); set by Ext.Labels.cs.</summary>
    public static Func<JsonElement, Type?> LabelType { get; set; } = _ => null;

    private static readonly HashSet<string> s_seriesSpecial = ["values", "mapping", "pointStyle"];

    /// <summary>The series keys that are not properties (mapping, pointStyle, <see cref="SeriesKeys"/>): extension
    /// series factories skip them in Spec.SetProperties and apply them with <see cref="ApplySeriesKeys"/>.</summary>
    public static IEnumerable<string> SeriesKeyNames => ["mapping", "pointStyle", .. SeriesKeys.Keys];

    /// <summary>For extension series factories (gauges, sankey): mapping, pointStyle and the <see cref="SeriesKeys"/>
    /// (visualStates, pointAnimation...) of <paramref name="v"/>, as the generic series path applies them.</summary>
    public static void ApplySeriesKeys(ISeries series, Type model, JsonElement v, SpecContext ctx)
    {
        if (v.TryGetProperty("mapping", out var mapping)) Reflect.SetMapping(series, model, mapping);
        AttachSeriesKeys(series, v, ctx);
    }

    private static void AttachSeriesKeys(ISeries series, JsonElement v, SpecContext ctx)
    {
        if (v.TryGetProperty("pointStyle", out var style)) PointStyles.Attach(series, style);
        foreach (var p in v.EnumerateObject())
            if (SeriesKeys.TryGetValue(p.Name, out var attach)) attach(series, p.Value, ctx);
    }

    /// <summary>
    /// Extra series keys that are not series properties (like "pointStyle"), handled by Ext.*.cs:
    /// name -> attach(series, json, ctx), called after the series has its properties and values.
    /// </summary>
    public static Dictionary<string, Action<ISeries, JsonElement, SpecContext>> SeriesKeys { get; } = new(StringComparer.OrdinalIgnoreCase);
    private static readonly JsonElement DefaultMapping = JsonDocument.Parse("{\"x\":\"=index\",\"y\":\"=model.value\"}").RootElement;

    /// <summary>"defaults": {"axis": {...}, "line": {...}, "series": {...}} - shared settings per type
    /// (what XAML styles/ControlThemes do), applied before the object's own properties.</summary>
    /// <summary>For extension factories: applies "defaults" for <paramref name="name"/> (and "series" for series).</summary>
    public static void ApplyTypeDefaults(object target, string name, SpecContext ctx) => ApplyDefaults(target, name, ctx);

    private static void ApplyDefaults(object target, string name, SpecContext ctx)
    {
        if (target is ISeries && ctx.Defaults.TryGetValue("series", out var all)) Spec.SetProperties(target, all, ctx);
        if (ctx.Defaults.TryGetValue(name, out var d)) Spec.SetProperties(target, d, ctx);
    }

    /// <summary>Values that are not plain JSON: colors, paints, paddings, points.</summary>
    public static bool TryConvertValue(JsonElement v, Type t, SpecContext ctx, out object? result)
    {
        result = null;
        if (t == typeof(SKColor)) result = Color(v);
        else if (t == typeof(LvcColor)) { var c = Color(v); result = new LvcColor(c.Red, c.Green, c.Blue, c.Alpha); }
        else if (t == typeof(Paint) && v.ValueKind == JsonValueKind.String) result = new SolidColorPaint(Color(v));
        else if (t == typeof(Paint) && v.ValueKind == JsonValueKind.Object) result = Paint(v, ctx);
        else if (t == typeof(Padding)) result = Quad(v) is var q ? new Padding(q[0], q[1], q[2], q[3]) : null;
        else if (t == typeof(Margin)) result = Quad(v) is var m ? new Margin((float)m[0], (float)m[1], (float)m[2], (float)m[3]) : null;
        else if (t == typeof(LvcPoint)) result = new LvcPoint(v[0].GetSingle(), v[1].GetSingle());
        else if (t == typeof(LvcPointD)) result = new LvcPointD(v[0].GetDouble(), v[1].GetDouble());
        else if (t == typeof(SKPoint)) result = new SKPoint(v[0].GetSingle(), v[1].GetSingle());
        else if (t == typeof(LvcSize)) result = new LvcSize(v[0].GetSingle(), v[1].GetSingle());
        else return false;
        return true;
    }

    public static SKColor Color(JsonElement v) => Color(v.GetString()!);

    /// <summary>#rgb, #argb, #rrggbb, #aarrggbb (alpha first, as XAML), with or without '#'.</summary>
    public static SKColor Color(string s) => SKColor.Parse(s);

    private static float[] Floats(JsonElement v) => v.EnumerateArray().Select(x => x.GetSingle()).ToArray();

    /// <summary>number = all sides; [x, y]; [left, top, right, bottom].</summary>
    private static double[] Quad(JsonElement v)
    {
        if (v.ValueKind == JsonValueKind.Number) { var a = v.GetDouble(); return [a, a, a, a]; }
        var x = v.EnumerateArray().Select(e => e.ValueKind == JsonValueKind.Null ? double.NaN : e.GetDouble()).ToArray(); // null = Auto (NaN)
        return x.Length == 2 ? [x[0], x[1], x[0], x[1]] : x;
    }

    private static readonly HashSet<string> s_paintCtorArgs = ["color", "stops", "start", "end", "center", "radius", "positions", "tileMode"];

    /// <summary>
    /// "#rrggbb" or {"type": "solid" | "linearGradient" | "radialGradient", ...}; any other key is a
    /// Paint property (strokeThickness, pathEffect, zIndex, fontFamily...).
    /// </summary>
    public static Paint Paint(JsonElement v, SpecContext? ctx = null)
    {
        var type = v.TryGetProperty("type", out var t) ? t.GetString() : throw new SpecException("a paint object needs \"type\" (solid, linearGradient, radialGradient)");
        float[]? positions = v.TryGetProperty("positions", out var pos) ? Floats(pos) : null;
        var tile = v.TryGetProperty("tileMode", out var tm) ? Reflect.ParseEnum<SKShaderTileMode>(tm.GetString()!) : SKShaderTileMode.Clamp;
        SKColor[] Stops() => v.GetProperty("stops").EnumerateArray().Select(x => Color(ctx is null ? x : Spec.Resolve(x, ctx))).ToArray();
        SKPoint Pt(string key, SKPoint d) => v.TryGetProperty(key, out var p) ? new SKPoint(p[0].GetSingle(), p[1].GetSingle()) : d;

        Paint paint = type switch
        {
            "solid" => v.TryGetProperty("color", out var c) ? new SolidColorPaint(Color(ctx is null ? c : Spec.Resolve(c, ctx))) : new SolidColorPaint(),
            "linearGradient" => new LinearGradientPaint(Stops(), Pt("start", new SKPoint(0, 0.5f)), Pt("end", new SKPoint(1, 0.5f)), positions, tile),
            "radialGradient" => new RadialGradientPaint(Stops(), Pt("center", new SKPoint(0.5f, 0.5f)), v.TryGetProperty("radius", out var r) ? r.GetSingle() : 0.5f, positions, tile),
            _ => throw new SpecException($"unknown paint '{type}'")
        };
        Spec.SetProperties(paint, v, ctx ?? new SpecContext(), s_paintCtorArgs);
        return paint;
    }
}
